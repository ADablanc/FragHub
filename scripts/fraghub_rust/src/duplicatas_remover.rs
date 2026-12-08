// src/duplicatas_remover.rs
use pyo3::prelude::*;
use rayon::prelude::*;
use crate::spectrum::Spectrum;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::Path;
use csv::WriterBuilder;

/// Columns never filled from a duplicate: they describe the kept spectrum itself (file, database,
/// identifier, hash, in silico status, comment) or are recomputed later (entropy, peaks).
const NOT_FILLED_FROM_DUPLICATES: [&str; 11] = ["FILENAME", "DATABASE_NAME", "FILEHASH", "SPECTRUMID", "SPLASH",
    "INCHIKEY", "PREDICTED", "COMMENT", "ENTROPY", "NUM PEAKS", "PEAKS_LIST"];

fn is_blank(v: Option<&String>) -> bool {
    v.map_or(true, |s| { let t = s.trim(); t.is_empty() || t.eq_ignore_ascii_case("nan") })
}

/// Values to copy into the kept spectrum from its deleted duplicates (same peaks, same molecule):
/// only for its empty columns, with the first non-empty value of the duplicates (in reading order).
/// No existing value is replaced. Before, the kept duplicate (the one with the most metadata
/// characters) could lack the retention time or collision energy that the other one had
/// (Metaboanalyst NEG: 283 RT and 61 energies lost out of 2,744 duplicates).
fn values_from_duplicates(kept: &HashMap<String, String>, removed: &[&HashMap<String, String>], columns: &[String]) -> Vec<(String, String)> {
    let mut fills = Vec::new();
    for col in columns {
        if NOT_FILLED_FROM_DUPLICATES.contains(&col.as_str()) || !is_blank(kept.get(col)) {
            continue;
        }
        if let Some(v) = removed.iter().filter_map(|m| m.get(col)).find(|v| !is_blank(Some(v))) {
            fills.push((col.clone(), v.trim().to_string()));
        }
    }
    fills
}

/// Removes duplicates (identical spectra), keeping the one that holds the most metadata.
/// The empty columns of the kept spectrum are filled with the values of its duplicates (`values_from_duplicates`).
///
/// For a Python developer: removing duplicates is very slow if poorly optimized (`drop_duplicates` etc.).
/// In Rust, a single pass (`O(N)`) is made over the spectra. The size (in characters) of each
/// spectrum's metadata is computed, and the index of the "winner" (the largest) is stored in
/// a hash table (`best_indices`) using a `(SPLASH, INCHIKEY)` tuple as a composite key.
pub fn remove_duplicatas_processing(
    py: Python,
    spectrum_list: Vec<Spectrum>,
    output_directory: String,
    ordered_columns: Vec<String>,
    update: bool,
    progress_callback: Option<PyObject>,
    total_items_callback: Option<PyObject>,
    prefix_callback: Option<PyObject>,
    item_type_callback: Option<PyObject>,
) -> PyResult<(Vec<Spectrum>, usize)> {

    let total_items = spectrum_list.len();

    // ⚠️ CRITICAL ORDER FOR THE VUE.JS INTERFACE
    if let Some(cb) = &total_items_callback { cb.call1(py, (total_items,))?; }
    if let Some(cb) = &prefix_callback { cb.call1(py, ("Removing duplicates:",))?; }
    if let Some(cb) = &item_type_callback { cb.call1(py, ("spectra",))?; }

    let mut best_indices: HashMap<(String, String), (usize, usize)> = HashMap::new();
    // Source databases of each duplicate group (for the UpSet report: otherwise only the database of the
    // kept spectrum was known, and the report could show no overlap between databases)
    let mut group_dbs: HashMap<(String, String), BTreeSet<String>> = HashMap::new();
    let mut empty_inchi_indices: Vec<usize> = Vec::new();
    // (SPLASH, INCHIKEY) group of each spectrum, to fill the winner from its duplicates
    let mut group_of: Vec<Option<(String, String)>> = vec![None; total_items];

    let mut processed = 0;

    // Metadata size of each spectrum, computed first in parallel (same value as before; the peaks text,
    // no longer kept in memory, is rebuilt to be counted, which made the loop slower)
    let row_sizes: Vec<usize> = py.allow_threads(|| {
        spectrum_list.par_iter().map(|spec| {
            let mut row_size = 0;
            for col in &ordered_columns {
                if col == "PEAKS_LIST" {
                    // The peaks text counts as before, when it was kept in the metadata
                    row_size += match spec.metadata.get(col) {
                        Some(val) => val.chars().count(),
                        None => crate::spectrum::peaks_text(&spec.peaks).len(),
                    };
                } else if let Some(val) = spec.metadata.get(col) {
                    row_size += val.chars().count();
                }
            }
            row_size
        }).collect()
    });

    for (i, spec) in spectrum_list.iter().enumerate() {
        crate::stop::check()?; // stop requested (stop.rs)
        let row_size = row_sizes[i];

        let splash = spec.metadata.get("SPLASH").cloned().unwrap_or_default();
        let inchikey = spec.metadata.get("INCHIKEY").map(|s| s.trim().to_string()).unwrap_or_default();

        if inchikey.is_empty() || inchikey.to_lowercase() == "nan" || inchikey.to_lowercase() == "none" {
            empty_inchi_indices.push(i);
        } else {
            let key = (splash, inchikey);
            group_of[i] = Some(key.clone());
            let db = spec.metadata.get("DATABASE_NAME").map(|s| s.trim().to_string()).unwrap_or_default();
            group_dbs.entry(key.clone()).or_default().insert(db);
            if let Some(&(_, best_size)) = best_indices.get(&key) {
                if row_size > best_size {
                    best_indices.insert(key, (i, row_size));
                }
            } else {
                best_indices.insert(key, (i, row_size));
            }
        }

        processed += 1;
        if processed % 1000 == 0 {
            if let Some(cb) = &progress_callback { cb.call1(py, (processed,))?; }
        }
    }

    let mut indices_to_keep: HashSet<usize> = HashSet::new();
    for &idx in &empty_inchi_indices { indices_to_keep.insert(idx); }
    for &(idx, _) in best_indices.values() { indices_to_keep.insert(idx); }

    let mut indices_to_delete: Vec<usize> = Vec::new();
    for i in 0..total_items {
        if !indices_to_keep.contains(&i) {
            indices_to_delete.push(i);
        }
    }

    if !indices_to_delete.is_empty() {
        let deleted_dir = Path::new(&output_directory).join("DELETED_SPECTRUMS");
        fs::create_dir_all(&deleted_dir)?;
        let file_path = deleted_dir.join("duplicatas_removed.csv");

        // Keep the history of previous runs (append mode, without reset_updates):
        // if the file already exists, the lines are appended instead of overwriting it.
        let is_append = update && file_path.exists();
        // Recorded before writing: restored as before if the run stops (output_guard.rs)
        crate::output_guard::prepare(&file_path, is_append).map_err(|e| pyo3::exceptions::PyIOError::new_err(e.to_string()))?;
        let file = std::fs::OpenOptions::new().write(true).create(true).append(is_append).truncate(!is_append).open(&file_path)
            .map_err(|e| pyo3::exceptions::PyIOError::new_err(e.to_string()))?;

        let mut wtr = WriterBuilder::new()
            .delimiter(b'\t')
            .quote(b'"')
            .has_headers(!is_append)
            .from_writer(file);

        if !is_append {
            let mut header = ordered_columns.clone();
            header.push("DELETION_REASON".to_string());
            wtr.write_record(&header).map_err(|e| pyo3::exceptions::PyIOError::new_err(e.to_string()))?;
        }

        for &idx in &indices_to_delete {
            let spec = &spectrum_list[idx];
            let mut record: Vec<String> = Vec::with_capacity(ordered_columns.len() + 1);

            for col in &ordered_columns {
                if col == "PEAKS_LIST" {
                    record.push(crate::spectrum::peaks_list_text(spec));
                } else {
                    record.push(spec.metadata.get(col).cloned().unwrap_or_default());
                }
            }
            record.push("spectrum deleted because it's a duplicate (SPLASH + INCHIKEY)".to_string());
            wtr.write_record(&record).map_err(|e| pyo3::exceptions::PyIOError::new_err(e.to_string()))?;
        }
        wtr.flush()?;
    }

    // Kept spectrum whose duplicates came from several databases: internal list of those databases
    // (key never written to the outputs; DATABASE_NAME stays that of the kept spectrum)
    let mut all_dbs: HashMap<usize, String> = HashMap::new();
    for (key, &(idx, _)) in &best_indices {
        if let Some(dbs) = group_dbs.get(key) {
            if dbs.len() > 1 {
                let list: Vec<&str> = dbs.iter().map(|s| s.as_str()).collect();
                all_dbs.insert(idx, list.join(crate::globals_vars::INTERNAL_LIST_SEP));
            }
        }
    }

    // Values taken from the duplicates for the empty columns of each winner
    let mut removed_by_group: HashMap<&(String, String), Vec<&HashMap<String, String>>> = HashMap::new();
    for &idx in &indices_to_delete {
        if let Some(key) = &group_of[idx] {
            removed_by_group.entry(key).or_default().push(&spectrum_list[idx].metadata);
        }
    }
    let mut fills_by_winner: HashMap<usize, Vec<(String, String)>> = HashMap::new();
    for (key, removed) in &removed_by_group {
        if let Some(&(winner, _)) = best_indices.get(*key) {
            let fills = values_from_duplicates(&spectrum_list[winner].metadata, removed, &ordered_columns);
            if !fills.is_empty() {
                fills_by_winner.insert(winner, fills);
            }
        }
    }
    drop(removed_by_group);

    let mut final_list = Vec::with_capacity(indices_to_keep.len());
    let mut current_idx = 0;
    for mut spec in spectrum_list.into_iter() {
        if indices_to_keep.contains(&current_idx) {
            if let Some(fills) = fills_by_winner.remove(&current_idx) {
                for (col, val) in fills {
                    spec.metadata.insert(col, val);
                }
            }
            if let Some(list) = all_dbs.remove(&current_idx) {
                spec.metadata.insert(crate::globals_vars::ALL_DATABASE_NAMES_KEY.to_string(), list);
            }
            final_list.push(spec);
        }
        current_idx += 1;
    }

    // ⚠️ GUARANTEE 100% TO CLOSE THE INTERFACE CLEANLY
    if let Some(cb) = &progress_callback { cb.call1(py, (total_items,))?; }

    Ok((final_list, indices_to_delete.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn empty_columns_filled_from_duplicates() {
        // Metaboanalyst NEG case: the kept duplicate has neither the RT nor the energy, the other one has them
        let cols: Vec<String> = ["SPECTRUMID", "COMMENT", "RT", "COLLISIONENERGY", "INSTRUMENTTYPE", "NAME"].iter().map(|s| s.to_string()).collect();
        let kept = meta(&[("SPECTRUMID", "RIKENPlaSMA004441"), ("RT", ""), ("COLLISIONENERGY", "nan"), ("INSTRUMENTTYPE", "LC-ESI-QTOF"), ("NAME", "Rutin")]);
        let a = meta(&[("SPECTRUMID", "PR1"), ("COMMENT", "autre"), ("RT", "  "), ("COLLISIONENERGY", "45"), ("INSTRUMENTTYPE", "ESI-QFT")]);
        let b = meta(&[("SPECTRUMID", "PR2"), ("RT", "4.518883"), ("COLLISIONENERGY", "20")]);
        let mut fills = values_from_duplicates(&kept, &[&a, &b], &cols);
        fills.sort();
        // RT: first non-empty value (b); energy: first duplicate (a); instrument and name kept;
        // identifier and comment never taken
        assert_eq!(fills, vec![("COLLISIONENERGY".to_string(), "45".to_string()), ("RT".to_string(), "4.518883".to_string())]);
        // Nothing to fill
        assert!(values_from_duplicates(&kept, &[], &cols).is_empty());
    }

    fn spectrum(pairs: &[(&str, &str)]) -> Spectrum {
        let mut s = Spectrum::default();
        s.metadata = meta(pairs);
        s.peaks = vec![(100.5, 1.0)];
        s
    }

    #[test]
    fn single_spectrum_kept_per_splash_and_inchikey() {
        let dir = std::env::temp_dir().join(format!("fraghub_doublons_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cols: Vec<String> = ["DATABASE_NAME", "SPLASH", "SPECTRUMID", "NAME", "INCHIKEY", "RT", "PEAKS_LIST"].iter().map(|s| s.to_string()).collect();
        let key = "RYYVLZVUVIJVGH-UHFFFAOYSA-N";
        let list = vec![
            spectrum(&[("SPECTRUMID", "COURT"), ("SPLASH", "s1"), ("INCHIKEY", key), ("DATABASE_NAME", "MoNA"), ("NAME", "Caf"), ("RT", "2.5")]),
            spectrum(&[("SPECTRUMID", "LONG"), ("SPLASH", "s1"), ("INCHIKEY", key), ("DATABASE_NAME", "GNPS"), ("NAME", "Caffeine, nom le plus long")]),
            // Same SPLASH, other molecule: not a duplicate
            spectrum(&[("SPECTRUMID", "AUTRE_MOLECULE"), ("SPLASH", "s1"), ("INCHIKEY", "REFJWTPEDVJJIY-UHFFFAOYSA-N")]),
            // Same molecule, other SPLASH: not a duplicate
            spectrum(&[("SPECTRUMID", "AUTRES_PICS"), ("SPLASH", "s2"), ("INCHIKEY", key)]),
            // Without InChIKey: never compared, all kept
            spectrum(&[("SPECTRUMID", "SANS_CLE_1"), ("SPLASH", "s3"), ("INCHIKEY", "")]),
            spectrum(&[("SPECTRUMID", "SANS_CLE_2"), ("SPLASH", "s3"), ("INCHIKEY", "nan")]),
        ];
        let (kept, removed) = crate::loaders::test_support::with_py(|py| remove_duplicatas_processing(
            py, list, dir.to_string_lossy().to_string(), cols, false, None, None, None, None)).unwrap();

        assert_eq!(removed, 1);
        let ids: Vec<&str> = kept.iter().map(|s| s.metadata["SPECTRUMID"].as_str()).collect();
        assert_eq!(ids, ["LONG", "AUTRE_MOLECULE", "AUTRES_PICS", "SANS_CLE_1", "SANS_CLE_2"]);   // reading order kept
        // The most complete one is kept; its empty field (RT) is taken from the duplicate; its own values stay
        let winner = &kept[0].metadata;
        assert_eq!((winner["RT"].as_str(), winner["NAME"].as_str(), winner["DATABASE_NAME"].as_str()), ("2.5", "Caffeine, nom le plus long", "GNPS"));
        // Source databases of the group, kept internally for the report (alphabetical order)
        assert_eq!(winner[crate::globals_vars::ALL_DATABASE_NAMES_KEY], format!("GNPS{}MoNA", crate::globals_vars::INTERNAL_LIST_SEP));
        assert!(!kept[1].metadata.contains_key(crate::globals_vars::ALL_DATABASE_NAMES_KEY));

        // The deleted duplicate is written with its reason
        let text = std::fs::read_to_string(dir.join("DELETED_SPECTRUMS").join("duplicatas_removed.csv")).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0], "DATABASE_NAME\tSPLASH\tSPECTRUMID\tNAME\tINCHIKEY\tRT\tPEAKS_LIST\tDELETION_REASON");
        assert!(lines[1].starts_with("MoNA\ts1\tCOURT\tCaf\t") && lines[1].ends_with("spectrum deleted because it's a duplicate (SPLASH + INCHIKEY)"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_duplicate_nothing_written() {
        let dir = std::env::temp_dir().join(format!("fraghub_sans_doublon_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let list = vec![spectrum(&[("SPECTRUMID", "A"), ("SPLASH", "s1"), ("INCHIKEY", "K1")]),
                        spectrum(&[("SPECTRUMID", "B"), ("SPLASH", "s2"), ("INCHIKEY", "K1")])];
        let (kept, removed) = crate::loaders::test_support::with_py(|py| remove_duplicatas_processing(
            py, list, dir.to_string_lossy().to_string(), vec!["SPECTRUMID".to_string()], false, None, None, None, None)).unwrap();
        assert_eq!((kept.len(), removed), (2, 0));
        assert!(!dir.exists());
    }
}
