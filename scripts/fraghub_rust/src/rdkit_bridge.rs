use pyo3::prelude::*;
use crate::spectrum::Spectrum;
use std::collections::HashMap;
use rayon::prelude::*;
use crate::globals_vars::{INDIGO_SMILES_CORRECTION_PATTERN, INCHIKEY_PATTERN};
use std::fs;
use std::path::Path;

/// Orchestrates the recomputation of formulas and masses with RDKit (in C++, see src/rdkit_native).
///
/// For a Python developer: this is where the "bridge" between the spectra and
/// RDKit is built. The crucial trick is the use of a `cache`
/// in RAM (HashMap). Since the same molecules come up often, Rust memorizes the RDKit results
/// so as never to compute the same thing twice. This is what brings the
/// computation time down from several hours to a few minutes.
pub fn process_mols(
    py: Python,
    mut spectrum_list: Vec<Spectrum>,
    output_directory: &str,
    deletion_report: &mut crate::deletion_report::DeletionReport,
    update: bool,
    progress_callback: Option<PyObject>,
    total_items_callback: Option<PyObject>,
    prefix_callback: Option<PyObject>,
    item_type_callback: Option<PyObject>,
) -> PyResult<Vec<Spectrum>> {

    if let Some(cb) = &prefix_callback { cb.call1(py, ("derivation and calculation (RDKit via Rust):",))?; }
    if let Some(cb) = &item_type_callback { cb.call1(py, ("rows",))?; }

    let total = spectrum_list.len();
    if let Some(cb) = &total_items_callback { cb.call1(py, (total, 0))?; }

    let mut valid_list = Vec::new();
    let mut deleted_count = 0;
    let mut deleted_rows = Vec::new();
    // Same columns as the other DELETED_SPECTRUMS files (DATABASE_NAME was missing)
    let columns = vec!["FILENAME", "DATABASE_NAME", "FILEHASH", "PREDICTED", "SPLASH", "SPECTRUMID", "RESOLUTION", "SYNON", "IONIZATION", "MSLEVEL", "FRAGMENTATIONMETHODE", "NAME", "PRECURSORMZ", "EXACTMASS", "AVERAGEMASS", "PRECURSORTYPE", "INSTRUMENTTYPE", "INSTRUMENT", "SMILES", "INCHI", "INCHIKEY", "COLLISIONENERGY", "FORMULA", "RT", "IONMODE", "COMMENT", "ENTROPY", "CLASSYFIRE_SUPERCLASS", "CLASSYFIRE_CLASS", "CLASSYFIRE_SUBCLASS", "NPCLASS_PATHWAY", "NPCLASS_SUPERCLASS", "NPCLASS_CLASS", "NUM PEAKS", "PEAKS_LIST", "DELETION_REASON"];

    // 1. Extract the unique molecules very quickly
    // New: includes PRECURSORTYPE and PRECURSORMZ for the PY1b fragmentation logic
    // Parallel computation (without holding the Python lock): each spectrum gives at most one key,
    // computed exactly as before, and the final set is the same (a set has no order).
    let unique_mols: std::collections::HashSet<(String, String, String)> = py.allow_threads(|| {
        spectrum_list.par_iter().filter_map(|spec| {
            let inchi = spec.metadata.get("INCHI").map(|s| s.as_str()).unwrap_or("");
            let smiles = spec.metadata.get("SMILES").map(|s| s.as_str()).unwrap_or("");
            let target_mol = if !inchi.is_empty() && inchi != "nan" { inchi } else { smiles };
            if !target_mol.is_empty() && target_mol != "nan" {
                let mut clean_mol = target_mol.to_string();
                if !clean_mol.contains("InChI=") {
                    clean_mol = INDIGO_SMILES_CORRECTION_PATTERN.replace_all(&clean_mol, "").to_string();
                }

                let precursortype = spec.metadata.get("PRECURSORTYPE").cloned().unwrap_or_default();
                let precursormz_raw = spec.metadata.get("PRECURSORMZ").map(|s| s.as_str()).unwrap_or("");
                let precursormz_str = if let Ok(mz) = precursormz_raw.parse::<f64>() {
                    format!("{:.4}", mz)
                } else {
                    "".to_string()
                };

                Some((clean_mol, precursortype, precursormz_str))
            } else {
                None
            }
        }).collect()
    });

    if let Some(cb) = &prefix_callback { cb.call1(py, ("RDKit calculation",))?; }

    // 2. RDKit computation: in C++ from Rust (src/rdkit_native).
    let total_unique = unique_mols.len();
    if let Some(cb) = &total_items_callback { cb.call1(py, (total_unique, 0))?; }

    let unique_mols_vec: Vec<(String, String, String)> = unique_mols.into_iter().collect();
    // Internal database: RDKit cache (passes 1 and 2) and fallback SMILES (pass 2)
    let state = crate::global_state::STATE.read().unwrap();
    let db = &state.compound_db;
    let mut cache = run_rdkit(py, unique_mols_vec, &progress_callback, db)?;

    // ==========================================
    // REPROCESSING LOGIC (PubChem fallback)
    // ==========================================
    if let Some(cb) = &prefix_callback { cb.call1(py, ("Checking failures & fallback PubChem (Pass 2)...",))?; }

    let smiles_column = db.column_id("SMILES");
    let mut unique_mols_pass2: std::collections::HashSet<(String, String, String)> = std::collections::HashSet::new();

    for spec in &mut spectrum_list {
        let inchi = spec.metadata.get("INCHI").cloned().unwrap_or_default();
        let smiles = spec.metadata.get("SMILES").cloned().unwrap_or_default();
        let used_inchi = !inchi.is_empty() && inchi != "nan";
        let mut target_mol = if used_inchi { inchi } else { smiles.clone() };

        if !target_mol.is_empty() && target_mol != "nan" {
            if !target_mol.contains("InChI=") {
                target_mol = INDIGO_SMILES_CORRECTION_PATTERN.replace_all(&target_mol, "").to_string();
            }
        }

        let precursortype = spec.metadata.get("PRECURSORTYPE").cloned().unwrap_or_default();
        let precursormz_raw = spec.metadata.get("PRECURSORMZ").map(|s| s.as_str()).unwrap_or("");
        let precursormz_str = if let Ok(mz) = precursormz_raw.parse::<f64>() {
            format!("{:.4}", mz)
        } else {
            "".to_string()
        };

        let cache_key = format!("{}|{}|{}", target_mol, precursortype, precursormz_str);

        let mut is_valid = false;
        if let Some(transforms) = cache.get(&cache_key) {
            if transforms.contains_key("EXACTMASS") {
                is_valid = true;
            }
        }

        if !is_valid {
            // RDKit failed. First fallback (option 3): the spectrum's SMILES, when its InChI was the one
            // computed and it also has a SMILES. It is computed in pass 2; if it fails too, the database
            // SMILES (below) is used instead, as before.
            if used_inchi && !smiles.trim().is_empty() && smiles != "nan" {
                let own_smiles = INDIGO_SMILES_CORRECTION_PATTERN.replace_all(&smiles, "").to_string();
                if !own_smiles.trim().is_empty() {
                    unique_mols_pass2.insert((own_smiles.clone(), precursortype.clone(), precursormz_str.clone()));
                    spec.metadata.insert(FALLBACK_OWN_SMILES.to_string(), own_smiles);
                }
            }
            // Second fallback: the database SMILES, found through the INCHIKEY.
            let inchikey = spec.metadata.get("INCHIKEY").cloned().unwrap_or_default();
            if INCHIKEY_PATTERN.is_match(&inchikey) {
                if let Some(loc) = db.locate(&inchikey) {
                    if let Some(fallback_smiles) = smiles_column.and_then(|id| db.value(loc, id)) {
                        if !fallback_smiles.trim().is_empty() && fallback_smiles.to_lowercase() != "nan" {
                            unique_mols_pass2.insert((fallback_smiles.clone(), precursortype, precursormz_str));
                            spec.metadata.insert("FALLBACK_SMILES_PY1".to_string(), fallback_smiles);
                        }
                    }
                }
            }
        }
    }

    if !unique_mols_pass2.is_empty() {
        if let Some(cb) = &prefix_callback { cb.call1(py, ("Processing molecules (Pass 2)...",))?; }
        let total_unique2 = unique_mols_pass2.len();
        if let Some(cb) = &total_items_callback { cb.call1(py, (total_unique2, 0))?; }
        
        let unique_mols_vec2: Vec<(String, String, String)> = unique_mols_pass2.into_iter().collect();
        let cache2 = run_rdkit(py, unique_mols_vec2, &progress_callback, db)?;
        
        // Merge the second cache into the first
        cache.extend(cache2);
    }
    // ==========================================

    if let Some(cb) = &prefix_callback { cb.call1(py, ("applying RDKit results to all spectra...",))?; }
    if let Some(cb) = &total_items_callback { cb.call1(py, (total, 0))?; }

    // 3. Apply the results in Rust at full speed
    for (i, mut spec) in spectrum_list.into_iter().enumerate() {
        let inchi = spec.metadata.get("INCHI").cloned().unwrap_or_default();
        let smiles = spec.metadata.get("SMILES").cloned().unwrap_or_default();
        let target_mol = if !inchi.is_empty() && inchi != "nan" { inchi.clone() } else { smiles.clone() };

        let mut clean_mol = String::new();
        if !target_mol.is_empty() && target_mol != "nan" {
            clean_mol = target_mol.clone();
            if !clean_mol.contains("InChI=") {
                clean_mol = INDIGO_SMILES_CORRECTION_PATTERN.replace_all(&clean_mol, "").to_string();
            }
        }

        let precursortype = spec.metadata.get("PRECURSORTYPE").cloned().unwrap_or_default();
        let precursormz_raw = spec.metadata.get("PRECURSORMZ").map(|s| s.as_str()).unwrap_or("");
        let precursormz_str = if let Ok(mz) = precursormz_raw.parse::<f64>() {
            format!("{:.4}", mz)
        } else {
            "".to_string()
        };

        // Fallback when the computation of the spectrum's molecule failed (pass 2): the spectrum's SMILES if it gave a
        // result, otherwise the database SMILES (which then replaces the spectrum's SMILES in the output, as before).
        let own = spec.metadata.remove(FALLBACK_OWN_SMILES);
        let from_db = spec.metadata.remove("FALLBACK_SMILES_PY1");
        let computed = |mol: &str| cache.get(&format!("{}|{}|{}", mol, precursortype, precursormz_str))
            .map_or(false, |t| t.contains_key("EXACTMASS"));
        match choose_fallback(own, from_db, computed) {
            Some(Fallback::OwnSmiles(s)) => clean_mol = s,
            Some(Fallback::DatabaseSmiles(s)) => {
                clean_mol = s.clone();
                spec.metadata.insert("SMILES".to_string(), s);
            }
            None => {}
        }
        
        let cache_key = format!("{}|{}|{}", clean_mol, precursortype, precursormz_str);

        if !clean_mol.is_empty() {
            if let Some(transforms) = cache.get(&cache_key) {
                for (k, v) in transforms {
                    spec.metadata.insert(k.clone(), computed_mass_text(k, v));
                }
            }
        }

        // Final check
        let final_ik = spec.metadata.get("INCHIKEY").cloned().unwrap_or_default();
        let final_em = spec.metadata.get("EXACTMASS").cloned().unwrap_or_default();
        
        if INCHIKEY_PATTERN.is_match(&final_ik) && !final_em.is_empty() && final_em != "nan" {
            valid_list.push(spec);
        } else {
            deleted_count += 1;
            spec.metadata.insert("DELETION_REASON".to_string(), "spectrum deleted because it has neither inchi nor smiles nor inchikey, even after re calculation (including PubChem fallback)".to_string());
            
            let mut row_vals = Vec::new();
            for col in &columns {
                if *col == "PEAKS_LIST" {
                    row_vals.push(crate::spectrum::peaks_list_text(&spec));
                } else {
                    row_vals.push(spec.metadata.get(*col).cloned().unwrap_or_default());
                }
            }
            deleted_rows.push(row_vals);
        }

        if (i + 1) % 1000 == 0 {
            if let Some(cb) = &progress_callback { cb.call1(py, (i + 1,))?; }
        }
    }

    if let Some(cb) = &progress_callback { cb.call1(py, (total,))?; }

    deletion_report.no_smiles_no_inchi_no_inchikey += deleted_count;

    // Writing the deletions if needed
    if !deleted_rows.is_empty() {
        let del_dir = Path::new(output_directory).join("DELETED_SPECTRUMS");
        fs::create_dir_all(&del_dir).unwrap_or_default();
        let file_path = del_dir.join("deleted_no_inchi_smiles_inchikey_after_re_calculation.csv");

        // Keep the history of previous runs (append mode, without reset_updates):
        // if the file already exists, append the rows instead of overwriting it.
        let is_append = update && file_path.exists();
        // Recorded before writing: restored as before if the run stops (output_guard.rs)
        crate::output_guard::prepare(&file_path, is_append).unwrap();
        let file = std::fs::OpenOptions::new().write(true).create(true).append(is_append).truncate(!is_append).open(&file_path).unwrap();
        let mut wtr = csv::WriterBuilder::new().delimiter(b'\t').has_headers(!is_append).from_writer(file);
        if !is_append {
            wtr.write_record(&columns).unwrap_or_default();
        }
        for row in deleted_rows {
            wtr.write_record(&row).unwrap_or_default();
        }
        wtr.flush().unwrap_or_default();
    }

    Ok(valid_list)
}


/// Temporary key: the spectrum's SMILES to try when its InChI could not be computed (removed before writing).
const FALLBACK_OWN_SMILES: &str = "FALLBACK_SMILES_OWN";

/// Fallback chosen for a spectrum whose molecule could not be computed.
#[derive(Debug, PartialEq)]
enum Fallback {
    /// The spectrum's SMILES (its InChI had failed): the spectrum's SMILES column is kept.
    OwnSmiles(String),
    /// SMILES from the internal database: it replaces the spectrum's SMILES.
    DatabaseSmiles(String),
}

/// Fallback order: the spectrum's SMILES if it was computed, otherwise the database SMILES (kept even if it
/// failed, as before: the spectrum is then deleted at the final check).
fn choose_fallback(own: Option<String>, from_db: Option<String>, computed: impl Fn(&str) -> bool) -> Option<Fallback> {
    match own {
        Some(s) if computed(&s) => Some(Fallback::OwnSmiles(s)),
        _ => from_db.map(Fallback::DatabaseSmiles),
    }
}

/// Computes the molecules with RDKit and returns the "molecule|adduct|m/z" -> results dictionary.
/// Computation in C++ (src/rdkit_native), spread over all cores.
/// Masses computed by RDKit (EXACTMASS, AVERAGEMASS): written with at most 8 decimals. The sum of the atom
/// masses sometimes gave "893.1832885220006" or "893.6960000000009". The other values (InChI, SMILES,
/// formula...) and an unreadable mass are returned as-is.
fn computed_mass_text(key: &str, value: &str) -> String {
    if key == "EXACTMASS" || key == "AVERAGEMASS" {
        if let Ok(mass) = value.parse::<f64>() {
            if mass.is_finite() {
                return crate::spectrum::computed_text(mass);
            }
        }
    }
    value.to_string()
}

fn run_rdkit(
    py: Python,
    mols: Vec<(String, String, String)>,
    progress_callback: &Option<PyObject>,
    db: &crate::compound_db::CompoundDb,
) -> PyResult<HashMap<String, HashMap<String, String>>> {
    crate::rdkit_native::run_parallel(py, mols, progress_callback.clone(), Some(db))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_spectrum_smiles_before_database() {
        let ok = |m: &str| m == "CCO" || m == "OCC";
        // InChI failed, spectrum SMILES computed: it is used, even if the database has a SMILES
        assert_eq!(choose_fallback(Some("CCO".into()), Some("OCC".into()), ok), Some(Fallback::OwnSmiles("CCO".into())));
        // Spectrum SMILES failed too: database SMILES
        assert_eq!(choose_fallback(Some("C1CC".into()), Some("OCC".into()), ok), Some(Fallback::DatabaseSmiles("OCC".into())));
        // No SMILES in the spectrum: the database, as before option 3
        assert_eq!(choose_fallback(None, Some("OCC".into()), ok), Some(Fallback::DatabaseSmiles("OCC".into())));
        // Database fallback kept even when it fails (the spectrum will be deleted at the final check, as before)
        assert_eq!(choose_fallback(None, Some("X".into()), ok), Some(Fallback::DatabaseSmiles("X".into())));
        // Nothing to try
        assert_eq!(choose_fallback(Some("C1CC".into()), None, ok), None);
        assert_eq!(choose_fallback(None, None, ok), None);
    }

    #[test]
    fn computed_masses_at_most_eight_decimals() {
        // Real values (MoNA022203, 2-Hydroxycyclohexane-1-carboxyl-CoA)
        assert_eq!(computed_mass_text("EXACTMASS", "893.1832885220006"), "893.18328852");
        assert_eq!(computed_mass_text("AVERAGEMASS", "893.6960000000009"), "893.696");
        // Already short: unchanged
        assert_eq!(computed_mass_text("EXACTMASS", "194.08037556"), "194.08037556");
        assert_eq!(computed_mass_text("AVERAGEMASS", "194.194"), "194.194");
        // Unreadable mass, and other fields (even if they look like a number): returned as-is
        assert_eq!(computed_mass_text("EXACTMASS", "nan"), "nan");
        assert_eq!(computed_mass_text("EXACTMASS", ""), "");
        assert_eq!(computed_mass_text("FORMULA", "893.1832885220006"), "893.1832885220006");
        assert_eq!(computed_mass_text("SMILES", "CCO"), "CCO");
    }
}
