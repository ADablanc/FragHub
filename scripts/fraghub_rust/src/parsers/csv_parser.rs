// src/parsers/csv_parser.rs
use pyo3::prelude::*;
use crate::spectrum::Spectrum;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader};

// Import of the hash generator
use crate::loaders::generate_file_hash;

// 1. Separator detection (as in your Python)
/// Detects whether the CSV file uses tabs (\t) or semicolons (;).
///
/// For a Python developer: `File::open` returns a `Result`. 
/// `if let Ok(file)` opens the file only if everything went well,
/// otherwise it moves on without crashing the program with an exception.
///
/// # Arguments
/// * `file_path` (&str) : Path to the CSV file.
///
/// # Returns
/// * `u8` : The byte matching the separator (`b'\t'` or `b';'`).
fn detect_separator(file_path: &str) -> u8 {
    if let Ok(file) = File::open(file_path) {
        let mut reader = BufReader::new(file);
        let mut first_line = String::new();
        if reader.read_line(&mut first_line).is_ok() {
            let tab_count = first_line.matches('\t').count();
            let semi_count = first_line.matches(';').count();
            if tab_count > semi_count {
                return b'\t'; // `b'\t'` is a byte, not a character (char).
            }
        }
    }
    b';'
}

// 2. Exact peak parsing following YOUR regex logic
/// Parses the peaks column (as a JSON string) into a Vec of (m/z, intensity) tuples.
/// 
/// For a Python developer: the loop goes through the results of a regex.
/// `if let (Ok(mz), Ok(intensity))` checks at the same time that the mass and the intensity 
/// can be converted from `str` to `float` (`f64`). If a value fails (e.g. malformed text),
/// the data point is silently skipped.
///
/// # Arguments
/// * `peak_list_string` (&str) : The raw string of the peak list.
///
/// # Returns
/// * `Vec<(f64, f64)>` : The list of `(m/z, intensity)` tuples.
fn parse_peak_list_native(peak_list_string: &str) -> Vec<(f64, f64)> {
    let mut peaks = Vec::new();
    for cap in crate::globals_vars::PEAK_LIST_JSON_PATTERN.captures_iter(peak_list_string) {
        let mz_str = cap[1].replace(",", ".");
        let int_str = cap[2].replace(",", ".");
        if let (Ok(mz), Ok(intensity)) = (mz_str.parse::<f64>(), int_str.parse::<f64>()) {
            peaks.push((mz, intensity)); // Tuples are used to save RAM
        }
    }
    peaks
}

// 3. The main function that replaces Pandas and csv_to_dict_processing
/// The main function that replaces the use of Pandas and Python's `csv_to_dict_processing`.
///
/// For a Python developer: this function is called directly from Python (thanks to `PyResult`).
/// `py: Python` is a token proving that Rust holds the Python GIL. 
/// It allows Python callbacks (for the progress bar) to be called safely.
///
/// # Arguments
/// * `py` (Python) : The PyO3 token.
/// * `csv_files` (Vec<String>) : List of paths to the CSV files.
/// * `keys_dict` (HashMap<String, String>) : Key mapping dictionary.
/// * `keys_list` (Vec<String>) : List of official keys to keep.
/// * `progress_callback` (Option<PyObject>) : Progress callback.
/// * `total_items_callback` (Option<PyObject>) : Total callback.
/// * `prefix_callback` (Option<PyObject>) : Prefix callback.
/// * `item_type_callback` (Option<PyObject>) : Item type callback.
///
/// # Returns
/// * `PyResult<Vec<Spectrum>>` : The consolidated list of all parsed spectra.
pub fn load_and_parse_csv(
    py: Python,
    csv_files: Vec<String>,
    keys_dict: HashMap<String, String>,
    keys_list: Vec<String>,
    input_db_names: std::collections::HashMap<String, String>,
    progress_callback: Option<PyObject>,
    total_items_callback: Option<PyObject>,
    prefix_callback: Option<PyObject>,
    item_type_callback: Option<PyObject>,
) -> PyResult<Vec<Spectrum>> {

    let mut result_list = Vec::new();

    for file_path in csv_files {
        let db_name = input_db_names.get(&file_path).cloned().unwrap_or_else(|| "Unknown".to_string());
        let file_hash = generate_file_hash(&file_path);
        let filename = std::path::Path::new(&file_path)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();

        let separator = detect_separator(&file_path);

        // Progress in bytes read, like the other readers (shown in MB / GB and MB/s / GB/s). Previously, a
        // first full read of the file counted its lines, only for the bar's total.
        let total_size = std::cmp::max(1, std::fs::metadata(&file_path).map(|m| m.len()).unwrap_or(0));
        if let Some(cb) = &total_items_callback { let _ = cb.call1(py, (total_size, 0)); }
        if let Some(cb) = &prefix_callback { let _ = cb.call1(py, (format!("Parsing {}", filename),)); }
        if let Some(cb) = &item_type_callback { let _ = cb.call1(py, ("bytes",)); }

        let mut local_result = py.allow_threads(|| {
            let mut inner_result_list = Vec::new();
            
            let mut rdr = csv::ReaderBuilder::new()
                .delimiter(separator)
                .has_headers(true)
                .from_path(&file_path)
                .map_err(|e| e.to_string())?;

            let headers: Vec<String> = rdr.headers()
                .map_err(|e| e.to_string())?
                .iter()
                .map(|h| h.to_lowercase())
                .collect();

            let mut last_update = std::time::Instant::now();

            // Line-by-line reading with read_record (what records() does), so that the reader's
            // position can be queried during the loop (progress bar)
            let mut record = csv::StringRecord::new();
            loop {
                crate::stop::check_str()?; // stop requested (stop.rs)
                if !rdr.read_record(&mut record).map_err(|e| e.to_string())? { break; }
                let mut spec = Spectrum::default();

                spec.metadata.insert("FILENAME".to_string(), filename.clone());
                // Input file name, kept internally (see globals_vars::INPUT_FILENAME_KEY)
                spec.metadata.insert(crate::globals_vars::INPUT_FILENAME_KEY.to_string(), filename.clone());
                let mut original_filename: Option<String> = None;
                spec.metadata.insert("FILEHASH".to_string(), file_hash.clone());
                spec.metadata.insert("DATABASE_NAME".to_string(), db_name.clone());

                for (i, field) in record.iter().enumerate() {
                    if i >= headers.len() { continue; }
                    let header = &headers[i];

                    if header == "peaks" || header == "peaks_list" {
                        spec.peaks = parse_peak_list_native(field);
                        continue;
                    }

                    if let Some(mapped_key) = keys_dict.get(header) {
                        // FILEHASH: the CSV file's own. FILENAME: a filled column gives the file name
                        // of the original database (the first one), otherwise it is the CSV file name
                        if mapped_key == "FILEHASH" { continue; }
                        if mapped_key == "FILENAME" {
                            let v = field.trim();
                            if original_filename.is_none() && !crate::globals_vars::EMPTY_PATTERN.is_match(v) {
                                original_filename = Some(v.to_string());
                            }
                            continue;
                        }
                        if keys_list.contains(mapped_key) {
                            // Unit carried by the column name (e.g. RTINSECONDS -> "70.99 s"), as for MSP/MGF/JSON
                            spec.metadata.insert(mapped_key.clone(),
                                crate::parsers::raw_metadata::keep_unit_from_key(header, field.to_string()));
                        }
                    }
                }
                if let Some(original) = original_filename {
                    spec.metadata.insert("FILENAME".to_string(), original);
                }

                for key in &keys_list {
                    if !spec.metadata.contains_key(key) && key != "PEAKS_LIST" {
                        spec.metadata.insert(key.clone(), "".to_string());
                    }
                }

                inner_result_list.push(spec);

                // Progress every 500 ms: position (in bytes) of the reader in the file
                if last_update.elapsed() > std::time::Duration::from_millis(500) {
                    if let Some(cb) = &progress_callback {
                        let position = rdr.position().byte();
                        Python::with_gil(|py| {
                            let _ = cb.call1(py, (position,));
                        });
                    }
                    last_update = std::time::Instant::now();
                }
            }
            Ok::<Vec<Spectrum>, String>(inner_result_list)
        }).map_err(crate::stop::io_error)?;
        
        result_list.append(&mut local_result);

        if let Some(cb) = &progress_callback { let _ = cb.call1(py, (total_size,)); }

        py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(1)); });
    }

    Ok(result_list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separator_detected_on_first_line() {
        let d = std::env::temp_dir().join(format!("fraghub_csv_sep_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (tab, semi) = (d.join("tab.csv"), d.join("semi.csv"));
        std::fs::write(&tab, "NAME\tSMILES\tPEAKS_LIST\nA\tC;C\t[]\n").unwrap();
        std::fs::write(&semi, "NAME;SMILES;PEAKS_LIST\nA;C\tC;[]\n").unwrap();
        assert_eq!(detect_separator(tab.to_str().unwrap()), b'\t');
        assert_eq!(detect_separator(semi.to_str().unwrap()), b';');
        assert_eq!(detect_separator(d.join("absent.csv").to_str().unwrap()), b';');   // unreadable file: ";"
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn peak_list_read() {
        assert_eq!(parse_peak_list_native("[[100.5, 1.0], [200, 50]]"), vec![(100.5, 1.0), (200.0, 50.0)]);
        assert_eq!(parse_peak_list_native("100.5 1\n200:3.5e2"), vec![(100.5, 1.0), (200.0, 350.0)]);
        // decimal comma (European CSV) on the intensity
        assert_eq!(parse_peak_list_native("100.5 1,5"), vec![(100.5, 1.5)]);
        assert!(parse_peak_list_native("").is_empty());
    }
}
