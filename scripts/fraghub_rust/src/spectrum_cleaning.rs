// src/spectrum_cleaning.rs
use pyo3::prelude::*;
use crate::spectrum::Spectrum;
use rayon::prelude::*;
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use csv::WriterBuilder;
use std::io::{BufWriter, Write};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Main engine for cleaning and filtering a list of spectra.
///
/// For a Python developer: this module coordinates all cleaning steps
/// (normalization, filters, entropy calculation) for a big chunk of spectra.
/// Note the elegant use of `Result<Ok, Err>` (where `Err` captures the rejected spectrum AND its reason).
/// Rejected spectra are then extracted and saved directly into "DELETED_SPECTRUMS" CSV files 
/// on the fly, without interrupting the main flow of valid spectra (`Ok`).
///
/// # Arguments
/// * `py` (Python) : The GIL access token.
/// * `spectrum_list` (Vec<Spectrum>) : List of spectra to clean.
/// * `output_directory` (String) : Output directory (where the deleted spectra are saved).
/// * `ordered_columns` (Vec<String>) : List of columns for the output CSV.
/// * `deletion_report` (&mut crate::deletion_report::DeletionReport) : Mutable structure tracking the deletion counters.
/// * `parameters_dict` (&std::collections::HashMap<String, f64>) : User parameters (thresholds, enabled filters...).
/// * `progress_callback` (Option<PyObject>) : Progress callback.
/// * `total_items_callback` (Option<PyObject>) : Total count callback.
/// * `prefix_callback` (Option<PyObject>) : Prefix callback.
/// * `item_type_callback` (Option<PyObject>) : Item type callback.
///
/// # Returns
/// * `PyResult<Vec<Spectrum>>` : The filtered list containing only the valid spectra.
pub fn spectrum_cleaning_processing(
    py: Python,
    spectrum_list: Vec<Spectrum>,
    output_directory: String,
    ordered_columns: Vec<String>,
    deletion_report: &mut crate::deletion_report::DeletionReport,
    parameters_dict: &std::collections::HashMap<String, f64>,
    update: bool,
    progress_callback: Option<PyObject>,
    total_items_callback: Option<PyObject>,
    prefix_callback: Option<PyObject>,
    item_type_callback: Option<PyObject>,
) -> PyResult<Vec<Spectrum>> {

    let total_items = spectrum_list.len();

    // ⚠️ ORDER IS CRITICAL FOR VUE.JS
    if let Some(cb) = &total_items_callback { cb.call1(py, (total_items,))?; }
    if let Some(cb) = &prefix_callback { cb.call1(py, ("cleaning spectrums:",))?; }
    if let Some(cb) = &item_type_callback { cb.call1(py, ("spectra",))?; }

    let context = {
        let state = crate::global_state::STATE.read().unwrap();
        crate::normalizer::NormalizerContext {
            adduct_pos: state.adduct_dict_pos.clone(),
            adduct_neg: state.adduct_dict_neg.clone(),
            adduct_massdiff_pos: state.adduct_massdiff_dict_pos.clone(),
            adduct_massdiff_neg: state.adduct_massdiff_dict_neg.clone(),
            instrument_tree: state.instrument_tree.clone(),
        }
    };

    // 2. Multi-threaded processing (Rayon)
    let chunk_size = 2000;
    let mut processed = 0;

    // FIX: a (metadata, peaks) tuple is now stored so the peaks are not lost!
    let mut kept_spectra = Vec::new();
    // Deleted spectra: written to DELETED_SPECTRUMS after each chunk, then freed (previously, they all stayed
    // in memory until the end of the step: several GB on a full database). The files are identical:
    // same lines, in the same order (chunk order), header written with the first chunk of a reason.
    let mut deleted_counts: HashMap<String, usize> = HashMap::new();
    let del_dir = Path::new(&output_directory).join("DELETED_SPECTRUMS");
    let written = AtomicUsize::new(0);

    // Spectra are MOVED chunk by chunk (not copied): each chunk is freed
    // as soon as it is processed, in parallel, instead of freeing the whole list at once at the end.
    let mut remaining = spectrum_list.into_iter();
    loop {
        crate::stop::check()?; // stop requested (stop.rs)
        let chunk: Vec<Spectrum> = remaining.by_ref().take(chunk_size).collect();
        if chunk.is_empty() {
            break;
        }
        let chunk_len = chunk.len();
        let results: Vec<_> = py.allow_threads(|| {
            chunk.into_par_iter().map(|spec| {
                let Spectrum { metadata: meta, peaks: spec_peaks } = spec;

                if spec_peaks.is_empty() {
                    return Err((meta, "spectrum deleted because peaks list is empty".to_string()));
                }

                let mut deletion_reason = None;
                // Call the Normalizer WITH the context
                let metadata_opt = crate::normalizer::values_normalizer::normalize_values(meta.clone(), &mut deletion_reason, &context);

                if let Some(mut valid_meta) = metadata_opt {
                    let filename = crate::globals_vars::input_filename(&valid_meta).to_string();
                    let instrument = valid_meta.get("INSTRUMENTTYPE").cloned().unwrap_or_default();
                    let is_gc = crate::globals_vars::is_gc_spectrum(&filename, &instrument);

                    let mut float_pmz: Option<f64> = None;

                    if !is_gc {
                        if let Some(pmz) = valid_meta.get("PRECURSORMZ") {
                            if let Some(caps) = crate::globals_vars::FLOAT_CHECK_PATTERN.captures(pmz) {
                                let matched_str = caps.get(1).unwrap().as_str();
                                let replaced = matched_str.replace(',', ".");
                                if let Ok(val) = replaced.parse::<f64>() {
                                    if val <= 0.0 { return Err((valid_meta, "spectrum deleted because precursor mz is less than or equal to zero.".to_string())); }
                                    // The corrected value is written (comma -> point), not the original text
                                    valid_meta.insert("PRECURSORMZ".to_string(), replaced);
                                    float_pmz = Some(val);
                                } else { return Err((valid_meta, "spectrum deleted because precursor mz field is empty or contains invalid characters (not a floating number).".to_string())); }
                            } else { return Err((valid_meta, "spectrum deleted because precursor mz field is empty or contains invalid characters (not a floating number).".to_string())); }
                        } else { return Err((valid_meta, "spectrum deleted because precursor mz field is empty or contains invalid characters (not a floating number).".to_string())); }
                    }

                    // Peak filtering (the spectrum's peaks are taken as is, without copying)
                    // Unusable peaks (NaN, infinite, <= 0 m/z or intensity) are removed BEFORE sorting:
                    // a NaN makes the comparison inconsistent and can crash the sort.
                    let mut peaks = crate::peaks_filters::filters::remove_non_positive_peaks(spec_peaks);
                    peaks.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

                    // Precursor charge read from the normalized adduct ("[M+2H]2+" -> 2); 1 if the adduct is not readable.
                    let charge = valid_meta.get("PRECURSORTYPE")
                        .and_then(|a| crate::adduct_mass_calculator::adduct_nmol_and_charge(a))
                        .map_or(1, |(_, z)| z);

                    let mut peak_del_reason = None;
                    peaks = crate::peaks_filters::filters::apply_filters(peaks, float_pmz, charge, &parameters_dict, &mut peak_del_reason);

                    if peaks.is_empty() {
                        let reason = peak_del_reason.unwrap_or_else(|| "spectrum deleted because peaks list is empty".to_string());
                        return Err((valid_meta, reason));
                    }

                    // Entropy calculation
                    let intensities: Vec<f64> = peaks.iter().map(|p| p.1).collect();
                    let entropy = crate::peaks_filters::entropy_calculation::entropy_calculation(&intensities);
                    valid_meta.insert("ENTROPY".to_string(), format!("{:.8}", entropy));

                    if *parameters_dict.get("remove_spectrum_under_entropy_score").unwrap_or(&0.0) == 1.0 {
                        let threshold = *parameters_dict.get("remove_spectrum_under_entropy_score_value").unwrap_or(&0.0);
                        if entropy < threshold {
                            return Err((valid_meta, "spectrum deleted because it's entropy score is lower than the threshold selected by the user.".to_string()));
                        }
                    }

                    // SPLASH of the WRITTEN peaks (after the filters), replacing the one of the file's peaks, computed at
                    // the "Generating SPLASH IDs" step and used for the update check
                    // (updates.json keeps the SPLASH of the file's peaks). Previously, the written SPLASH no longer matched
                    // the written peaks as soon as a filter removed some, and two spectra that became identical after
                    // filtering kept two SPLASH: they were not deduplicated (SPLASH + InChIKey).
                    // Deleted spectra keep, in DELETED_SPECTRUMS, the SPLASH of their file's peaks.
                    if let Some(splash) = crate::splash_generator::splash_of_peaks(&peaks) {
                        valid_meta.insert("SPLASH".to_string(), splash);
                    }

                    valid_meta.insert("NUM PEAKS".to_string(), peaks.len().to_string());
                    // Peaks are no longer copied as text into PEAKS_LIST (they were kept twice in
                    // memory): the text is built where it is written (crate::spectrum::peaks_text).

                    // FIX: the metadata AND the filtered peaks are returned
                    Ok((valid_meta, peaks))
                } else {
                    Err((meta, deletion_reason.unwrap_or_else(|| "Unknown deletion reason".to_string())))
                }
            }).collect()
        });

        // Split successes and errors
        let mut deleted_chunk: Vec<(String, Vec<HashMap<String, String>>)> = Vec::new();
        for res in results {
            match res {
                Ok((meta, peaks)) => kept_spectra.push((meta, peaks)), // FIX: the tuple is saved
                Err((mut meta, reason)) => {
                    meta.insert("DELETION_REASON".to_string(), reason.clone());
                    match deleted_chunk.iter_mut().find(|(r, _)| *r == reason) {
                        Some((_, group)) => group.push(meta),
                        None => deleted_chunk.push((reason, vec![meta])),
                    }
                }
            }
        }
        // Writing this chunk's deletions: first chunk of a reason as before (appended to the existing file
        // only in update mode), following chunks appended after it
        if !deleted_chunk.is_empty() {
            fs::create_dir_all(&del_dir)?;
            let (first, next): (Vec<_>, Vec<_>) = deleted_chunk.into_iter().partition(|(r, _)| !deleted_counts.contains_key(r));
            for (r, group) in first.iter().chain(next.iter()) {
                *deleted_counts.entry(r.clone()).or_insert(0) += group.len();
            }
            py.allow_threads(|| {
                write_deletion_files(first, &del_dir, &ordered_columns, update, &written);
                write_deletion_files(next, &del_dir, &ordered_columns, true, &written);
            });
        }

        processed += chunk_len;
        if let Some(cb) = &progress_callback { cb.call1(py, (processed,))?; }
    }

    // 3. LIVE update of the RUST DeletionReport OBJECT (natively!)
    for (reason, &count) in &deleted_counts {
        match reason.as_str() {
            "spectrum deleted because peaks list is empty" => deletion_report.no_peaks_list += count,
            "spectrum deleted because precursor mz is less than or equal to zero." => deletion_report.no_precursor_mz += count,
            "spectrum deleted because precursor mz field is empty or contains invalid characters (not a floating number)." => deletion_report.no_precursor_mz += count,
            "spectrum deleted because it's entropy score is lower than the threshold selected by the user." => deletion_report.low_entropy_score += count,
            "spectrum deleted because it has neither inchi nor smiles nor inchikey" => deletion_report.no_smiles_no_inchi_no_inchikey += count,
            // Suspects (structure of a related molecule): counted with the spectra without a usable structure
            crate::normalizer::delete_no_smiles_no_inchi::SUSPECT_REASON => deletion_report.no_smiles_no_inchi_no_inchikey += count,
            "spectrum deleted because its adduct field is empty or the value entered is not an adduct" => deletion_report.no_or_bad_adduct += count,
            "spectrum deleted because the adduct corresponds to the wrong ionization mode (neg adduct in pos ionmode)." => deletion_report.no_or_bad_adduct += count,
            "spectrum deleted because the adduct corresponds to the wrong ionization mode (pos adduct in neg ionmode)." => deletion_report.no_or_bad_adduct += count,
            // Unknown ionization mode: counted with the adduct problems (same report section)
            crate::normalizer::check_for_bad_adduct::IONMODE_MISSING_REASON => deletion_report.no_or_bad_adduct += count,
            "spectrum deleted because its number of peaks is below the threshold chosen by the user" => deletion_report.minimum_peaks_not_requiered += count,
            "spectrum deleted because peaks list is empty after removing peaks above precursor m/z" => deletion_report.all_peaks_above_precursor_mz += count,
            "spectrum deleted because peaks list is empty after removing peaks out of mz range choiced by the user" => deletion_report.no_peaks_in_mz_range += count,
            "spectrum deleted because peaks list does not contain minimum number of high peaks required according to the value choiced by the user" => deletion_report.minimum_high_peaks_not_requiered += count,
            _ => continue,
        }
    }

    if let Some(cb) = &progress_callback { cb.call1(py, (total_items,))?; }

    // 4. The deletion CSVs were written chunk by chunk (see above)
    let total_deleted: usize = deleted_counts.values().sum();
    if total_deleted > 0 {
        if let Some(cb) = &total_items_callback { let _ = cb.call1(py, (total_deleted,)); }
        if let Some(cb) = &item_type_callback { let _ = cb.call1(py, ("rows",)); }
        if let Some(cb) = &progress_callback { let _ = cb.call1(py, (written.load(Ordering::Relaxed),)); }
    }

    let final_list = py.allow_threads(|| {
        // 5. Rebuild the final list, with a "compaction" pass: the field table keeps its maximum
        // size after reading and normalization (raw fields and internal keys removed), and a filtered
        // peak list may keep extra reserved space. That space is given back (values unchanged).
        kept_spectra.into_par_iter().map(|(mut meta, mut peaks)| {
            for value in meta.values_mut() {
                value.shrink_to_fit();
            }
            meta.shrink_to_fit();
            peaks.shrink_to_fit();
            Spectrum { metadata: meta, peaks }
        }).collect::<Vec<Spectrum>>()
    });

    Ok(final_list)
}

/// Name of the deletion CSV file for a given reason (list unchanged).
pub(crate) fn deletion_file_name(reason: &str) -> &'static str {
    match reason {
                    "spectrum deleted because peaks list is empty" => "peaks_list_is_empty.csv",
                    "spectrum deleted because precursor mz is less than or equal to zero." => "precursor_mz_less_than_or_equal_zero.csv",
                    "spectrum deleted because it's entropy score is lower than the threshold selected by the user." => "entropy_score_lower_than_threshold.csv",
                    "spectrum deleted because precursor mz field is empty or contains invalid characters (not a floating number)." => "precursor_mz_invalid_or_empty.csv",
                    "spectrum deleted because it has neither inchi nor smiles nor inchikey" => "no_inchi_smiles_or_inchikey.csv",
                    crate::normalizer::delete_no_smiles_no_inchi::SUSPECT_REASON => "suspect_related_structure.csv",
                    "spectrum deleted because its adduct field is empty or the value entered is not an adduct" => "adduct_empty_or_invalid.csv",
                    "spectrum deleted because the adduct corresponds to the wrong ionization mode (neg adduct in pos ionmode)." => "wrong_adduct_neg_in_pos.csv",
                    "spectrum deleted because the adduct corresponds to the wrong ionization mode (pos adduct in neg ionmode)." => "wrong_adduct_pos_in_neg.csv",
                    crate::normalizer::check_for_bad_adduct::IONMODE_MISSING_REASON => "ionmode_missing_or_invalid.csv",
                    // "Mass & Adduct Correction" step (mz_correction.rs)
                    crate::mz_correction::MZ_NO_MATCHING_ADDUCT_REASON => "precursor_mz_matches_no_adduct.csv",
                    crate::mz_correction::LOW_RESOLUTION_MS2_REASON => "low_resolution_ms2.csv",
                    crate::mz_correction::MS2_CHEMICAL_CRASH_REASON => "ms2_chemical_crash_test.csv",
                    "spectrum deleted because its number of peaks is below the threshold chosen by the user" => "number_of_peaks_below_threshold.csv",
                    "spectrum deleted because peaks list is empty after removing peaks above precursor m/z" => "peaks_empty_after_above_precursor_mz_removal.csv",
                    "spectrum deleted because peaks list is empty after removing peaks out of mz range choiced by the user" => "peaks_empty_after_mz_range_removal.csv",
                    "spectrum deleted because peaks list does not contain minimum number of high peaks required according to the value choiced by the user" => "insufficient_high_peaks.csv",
                    _ => "other_deletions.csv"
    }
}

/// Number of rows prepared per chunk, and number of chunks prepared in parallel before
/// being written (limits the memory used by text waiting to be written).
const ROWS_PER_CHUNK: usize = 2000;
const CHUNKS_PER_BATCH: usize = 64;

/// Writes the DELETED_SPECTRUMS CSVs: one file per reason, as before.
///
/// The row text is prepared in parallel in chunks (each chunk with a CSV writer
/// configured identically), then the chunks are written in order. A CSV writer produces
/// exactly the same text for a row whatever it wrote before: the resulting file
/// is therefore identical, byte for byte, to the one from the old row-by-row writing.
pub(crate) fn write_deletion_files(
    groups: Vec<(String, Vec<HashMap<String, String>>)>,
    del_dir: &Path,
    ordered_columns: &[String],
    update: bool,
    written: &AtomicUsize,
) {
    let new_writer = |is_append: bool| {
        WriterBuilder::new().delimiter(b'\t').quote(b'"').has_headers(!is_append).from_writer(Vec::new())
    };
    groups.into_par_iter().for_each(|(reason, group)| {
        let file_path = del_dir.join(deletion_file_name(&reason));
        // The history of previous runs is preserved (append mode, without reset_updates):
        // if the file already exists, the rows are appended instead of overwriting it.
        let is_append = update && file_path.exists();
        // Recorded before writing: restored as before if the run stops (output_guard.rs)
        crate::output_guard::prepare(&file_path, is_append).unwrap();
        let file = std::fs::OpenOptions::new().write(true).create(true).append(is_append).truncate(!is_append).open(&file_path).unwrap();
        let mut out = BufWriter::with_capacity(4 * 1024 * 1024, file);
        if !is_append {
            let mut header = ordered_columns.to_vec();
            header.push("DELETION_REASON".to_string());
            let mut wtr = new_writer(is_append);
            wtr.write_record(&header).unwrap();
            out.write_all(&wtr.into_inner().unwrap()).unwrap();
        }

        for batch in group.chunks(ROWS_PER_CHUNK * CHUNKS_PER_BATCH) {
            let texts: Vec<Vec<u8>> = batch.par_chunks(ROWS_PER_CHUNK).map(|rows| {
                let mut wtr = new_writer(is_append);
                for meta in rows {
                    let mut record = Vec::with_capacity(ordered_columns.len() + 1);
                    for col in ordered_columns {
                        record.push(meta.get(col).map(|s| s.as_str()).unwrap_or(""));
                    }
                    record.push(meta.get("DELETION_REASON").map(|s| s.as_str()).unwrap_or(""));
                    wtr.write_record(&record).unwrap();
                }
                wtr.into_inner().unwrap()
            }).collect();
            for text in &texts {
                out.write_all(text).unwrap();
            }
            written.fetch_add(batch.len(), Ordering::Relaxed);
        }
        out.flush().unwrap();
    });
}


#[cfg(test)]
mod tests {
    use super::*;

    /// Exact copy of the old writing (a CSV writer directly on the file, row by row).
    fn old_writing(groups: &[(String, Vec<HashMap<String, String>>)], del_dir: &Path, ordered_columns: &[String], update: bool) {
        for (reason, group) in groups {
            let file_path = del_dir.join(deletion_file_name(reason));
            let is_append = update && file_path.exists();
            let file = std::fs::OpenOptions::new().write(true).create(true).append(is_append).truncate(!is_append).open(&file_path).unwrap();
            let mut wtr = WriterBuilder::new().delimiter(b'\t').quote(b'"').has_headers(!is_append).from_writer(file);
            if !is_append {
                let mut header = ordered_columns.to_vec();
                header.push("DELETION_REASON".to_string());
                wtr.write_record(&header).unwrap();
            }
            for meta in group {
                let mut record = Vec::with_capacity(ordered_columns.len() + 1);
                for col in ordered_columns {
                    record.push(meta.get(col).cloned().unwrap_or_default());
                }
                record.push(meta.get("DELETION_REASON").cloned().unwrap_or_default());
                wtr.write_record(&record).unwrap();
            }
            wtr.flush().unwrap();
        }
    }

    fn test_data() -> (Vec<String>, Vec<(String, Vec<HashMap<String, String>>)>) {
        let cols: Vec<String> = ["NAME", "SMILES", "COMMENT", "PEAKS_LIST"].iter().map(|s| s.to_string()).collect();
        let tricky = ["simple", "avec\ttabulation", "avec \"guillemets\"", "multi\nligne", "", " espaces ", "é ü 中", "\"", "a;b,c"];
        let mut groups = Vec::new();
        for (g, reason) in ["spectrum deleted because peaks list is empty", "motif inconnu"].iter().enumerate() {
            let mut rows = Vec::new();
            // More rows than a full batch (ROWS_PER_CHUNK * CHUNKS_PER_BATCH) to test batching
            for i in 0..(ROWS_PER_CHUNK * CHUNKS_PER_BATCH + 4321 + g) {
                let mut m = HashMap::new();
                m.insert("NAME".to_string(), format!("cpd {i} {}", tricky[i % tricky.len()]));
                if i % 3 != 0 { m.insert("SMILES".to_string(), tricky[(i / 3) % tricky.len()].to_string()); }
                m.insert("PEAKS_LIST".to_string(), "10.00000000 20.00000000\n30.00000000 40.00000000".to_string());
                m.insert("DELETION_REASON".to_string(), reason.to_string());
                rows.push(m);
            }
            groups.push((reason.to_string(), rows));
        }
        (cols, groups)
    }

    #[test]
    fn deletion_csvs_identical_to_old_writing() {
        let base = std::env::temp_dir().join(format!("fraghub_deletion_test_{}", std::process::id()));
        let (old_dir, new_dir) = (base.join("old"), base.join("new"));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&old_dir).unwrap();
        fs::create_dir_all(&new_dir).unwrap();
        let (cols, groups) = test_data();

        // First run, then a second one in append mode (update = true, files already present)
        for update in [false, true] {
            old_writing(&groups, &old_dir, &cols, update);
            let written = AtomicUsize::new(0);
            write_deletion_files(groups.clone(), &new_dir, &cols, update, &written);
            assert_eq!(written.load(Ordering::Relaxed), groups.iter().map(|(_, g)| g.len()).sum::<usize>());
            for (reason, _) in &groups {
                let name = deletion_file_name(reason);
                let a = fs::read(old_dir.join(name)).unwrap();
                let b = fs::read(new_dir.join(name)).unwrap();
                assert!(a == b, "file {name} differs (update = {update})");
            }
        }
        let _ = fs::remove_dir_all(&base);
    }
}
