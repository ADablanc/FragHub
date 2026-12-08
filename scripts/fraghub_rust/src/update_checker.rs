// src/update_checker.rs
use pyo3::prelude::*;
use crate::spectrum::Spectrum;
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use csv::WriterBuilder;

/// Checks which spectra were already processed in a previous session.
///
/// For a Python developer: a Python "set" uses hash tables. In Rust,
/// a `HashSet` is used. The difference is that the `.contains()` lookup is guaranteed `O(1)`
/// very strictly and deterministically at the RAM level, where Python adds an abstraction layer ("overhead").
pub fn check_for_update_processing(
    py: Python,
    spectrum_list: Vec<Spectrum>,
    output_directory: String,
    ordered_columns: Vec<String>,
    append_mode: bool,
    progress_callback: Option<PyObject>,
    total_items_callback: Option<PyObject>,
    prefix_callback: Option<PyObject>,
    item_type_callback: Option<PyObject>,
) -> PyResult<(Vec<Spectrum>, bool, usize)> {

    let total_items = spectrum_list.len();

    // ⚠️ CRITICAL ORDER FOR THE VUE.JS INTERFACE
    if let Some(cb) = &total_items_callback { cb.call1(py, (total_items,))?; }
    if let Some(cb) = &prefix_callback { cb.call1(py, ("Checking for updates:",))?; }
    if let Some(cb) = &item_type_callback { cb.call1(py, ("spectra",))?; }

    // 1. Read the existing updates.json file
    let update_file_path = Path::new(&output_directory).join("updates.json");
    let mut splash_set: HashSet<String> = HashSet::new();
    let mut json_data = serde_json::json!({"SPLASH_LIST": {}});

    if update_file_path.exists() {
        if let Ok(file) = fs::File::open(&update_file_path) {
            if let Ok(parsed) = serde_json::from_reader::<_, serde_json::Value>(file) {
                json_data = parsed;
                if let Some(splash_list) = json_data.get("SPLASH_LIST").and_then(|v| v.as_object()) {
                    for key in splash_list.keys() {
                        splash_set.insert(key.clone()); // Store the known SPLASH keys in an ultra-fast hash
                    }
                }
            }
        }
    }

    // --- FIX: use a HashSet for an O(1) lookup ---
    let mut indices_to_keep: HashSet<usize> = HashSet::new();
    let mut indices_to_delete = Vec::new();
    let mut new_splashes = Vec::new();
    let mut processed = 0;

    // 2. Walk through the spectra
    for (i, spec) in spectrum_list.iter().enumerate() {
        crate::stop::check()?; // stop requested (stop.rs)
        let splash = spec.metadata.get("SPLASH").cloned().unwrap_or_default();

        if !splash.is_empty() && splash_set.contains(&splash) {
            indices_to_delete.push(i); // Already seen -> delete
        } else {
            // --- FIX: use .insert() instead of .push() ---
            indices_to_keep.insert(i); // New -> keep
            if !splash.is_empty() {
                new_splashes.push(splash);
            }
        }

        processed += 1;
        if processed % 1000 == 0 {
            if let Some(cb) = &progress_callback { cb.call1(py, (processed,))?; }
        }
    }

    // ⚠️ GUARANTEE 100% OF STEP 2
    if let Some(cb) = &progress_callback { cb.call1(py, (total_items,))?; }
    if let Some(cb) = &prefix_callback { cb.call1(py, ("Saving updates and logs...",))?; }

    let (final_list, update, deleted_count) = py.allow_threads(|| {
        // 3. Write the deleted duplicates to the CSV
        if !indices_to_delete.is_empty() {
            let deleted_dir = Path::new(&output_directory).join("DELETED_SPECTRUMS");
            fs::create_dir_all(&deleted_dir)?;
            let file_path = deleted_dir.join("previously_cleaned.csv");

            // Keep the history of previous runs (append mode, without reset_updates):
            // if the file already exists, the lines are appended instead of overwriting it.
            let is_append = append_mode && file_path.exists();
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
                    record.push(spec.metadata.get(col).cloned().unwrap_or_default());
                }
                record.push("spectrum deleted because already processed in a previous run.".to_string());
                wtr.write_record(&record).map_err(|e| pyo3::exceptions::PyIOError::new_err(e.to_string()))?;
            }
            wtr.flush()?;
        }

        // 4. Update the JSON file
        let update = !new_splashes.is_empty();
        if update {
            crate::output_guard::prepare(&update_file_path, false).map_err(|e| pyo3::exceptions::PyIOError::new_err(e.to_string()))?;
            let file = std::fs::File::create(&update_file_path).map_err(|e| pyo3::exceptions::PyIOError::new_err(e.to_string()))?;
            let mut wtr = std::io::BufWriter::new(file);
            use std::io::Write;
            
            wtr.write_all(b"{\"SPLASH_LIST\":{").map_err(|e| pyo3::exceptions::PyIOError::new_err(e.to_string()))?;
            
            let mut first = true;
            for s in &splash_set {
                if !first { wtr.write_all(b",").map_err(|e| pyo3::exceptions::PyIOError::new_err(e.to_string()))?; }
                serde_json::to_writer(&mut wtr, s).map_err(|e| pyo3::exceptions::PyIOError::new_err(e.to_string()))?;
                wtr.write_all(b":true").map_err(|e| pyo3::exceptions::PyIOError::new_err(e.to_string()))?;
                first = false;
            }
            // The same SPLASH can belong to several spectra of the run (duplicates removed later,
            // or the same spectrum with another InChIKey): it is written only once.
            let mut written: HashSet<&String> = HashSet::new();
            for s in &new_splashes {
                if !written.insert(s) { continue; }
                if !first { wtr.write_all(b",").map_err(|e| pyo3::exceptions::PyIOError::new_err(e.to_string()))?; }
                serde_json::to_writer(&mut wtr, s).map_err(|e| pyo3::exceptions::PyIOError::new_err(e.to_string()))?;
                wtr.write_all(b":true").map_err(|e| pyo3::exceptions::PyIOError::new_err(e.to_string()))?;
                first = false;
            }
            
            wtr.write_all(b"}}").map_err(|e| pyo3::exceptions::PyIOError::new_err(e.to_string()))?;
            wtr.flush().map_err(|e| pyo3::exceptions::PyIOError::new_err(e.to_string()))?;
        }

        // 5. Build the final list
        let mut final_list = Vec::with_capacity(indices_to_keep.len());
        let mut current_idx = 0;
        for spec in spectrum_list.into_iter() {
            if indices_to_keep.contains(&current_idx) {
                final_list.push(spec);
            }
            current_idx += 1;
        }

        Ok::<_, pyo3::PyErr>((final_list, update, indices_to_delete.len()))
    })?;

    // Return the new list, the boolean (was there an update?), and the number of deleted spectra
    Ok((final_list, update, deleted_count))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loaders::test_support::with_py;

    fn make_spectrum(splash: &str, name: &str) -> Spectrum {
        let mut s = Spectrum::default();
        s.metadata.insert("SPLASH".into(), splash.into());
        s.metadata.insert("NAME".into(), name.into());
        s
    }

    fn names(list: &[Spectrum]) -> Vec<String> {
        list.iter().map(|s| s.metadata["NAME"].clone()).collect()
    }

    #[test]
    fn already_processed_spectra_removed_and_new_ones_recorded() {
        let d = std::env::temp_dir().join(format!("fraghub_updates_{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("updates.json"), r#"{"SPLASH_LIST":{"splash-ancien":true}}"#).unwrap();
        let cols = vec!["NAME".to_string(), "SPLASH".to_string()];
        let list = vec![make_spectrum("splash-ancien", "A"), make_spectrum("splash-nouveau", "B"), make_spectrum("splash-nouveau", "C"), make_spectrum("", "D")];
        let (kept, updated, deleted) = with_py(|py| check_for_update_processing(
            py, list, d.to_string_lossy().to_string(), cols.clone(), false, None, None, None, None)).unwrap();
        assert_eq!(names(&kept), vec!["B", "C", "D"]);   // order kept; without SPLASH: kept
        assert!(updated);
        assert_eq!(deleted, 1);
        let json: serde_json::Value = serde_json::from_str(&fs::read_to_string(d.join("updates.json")).unwrap()).unwrap();
        let splashes = json["SPLASH_LIST"].as_object().unwrap();
        assert_eq!(splashes.len(), 2);   // new SPLASH written only once
        assert!(splashes.contains_key("splash-ancien") && splashes.contains_key("splash-nouveau"));
        let csv_text = fs::read_to_string(d.join("DELETED_SPECTRUMS").join("previously_cleaned.csv")).unwrap();
        let lines: Vec<&str> = csv_text.lines().collect();
        assert_eq!(lines[0], "NAME\tSPLASH\tDELETION_REASON");
        assert_eq!(lines[1], "A\tsplash-ancien\tspectrum deleted because already processed in a previous run.");

        // Next run in append mode: B and C are now known, the line is appended without a new header
        let (kept, updated, deleted) = with_py(|py| check_for_update_processing(
            py, vec![make_spectrum("splash-nouveau", "B2")], d.to_string_lossy().to_string(), cols, true, None, None, None, None)).unwrap();
        assert!(kept.is_empty() && !updated && deleted == 1);
        let csv_text = fs::read_to_string(d.join("DELETED_SPECTRUMS").join("previously_cleaned.csv")).unwrap();
        assert_eq!(csv_text.lines().count(), 3);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn first_run_without_updates_file() {
        let d = std::env::temp_dir().join(format!("fraghub_updates_vide_{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        let (kept, updated, deleted) = with_py(|py| check_for_update_processing(
            py, vec![make_spectrum("s1", "A")], d.to_string_lossy().to_string(), vec!["NAME".into()], false, None, None, None, None)).unwrap();
        assert_eq!((kept.len(), updated, deleted), (1, true, 0));
        assert!(!d.join("DELETED_SPECTRUMS").exists());
        let _ = fs::remove_dir_all(&d);
    }
}
