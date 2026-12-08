// src/loaders/json_loader.rs
//! Reads JSON files holding an array (GNPS format).
use pyo3::prelude::*;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::time::{Duration, Instant};

use super::generate_file_hash;

// ----------------------------------------------------------------------
// RUST NATIVE JSON LOADER (Array Format - GNPS)
// ----------------------------------------------------------------------
/// Reader for very large JSON files.
///
/// For a Python developer: instead of a `json.load()` that would load
/// a 5 GB file entirely into RAM (and would probably crash the machine with an OutOfMemoryError),
/// the file is read "piece by piece" (chunks) through a `BufReader`.
/// The bytes (`bytes`) from disk are scanned directly to extract the spectra one by one very quickly.
///
/// # Arguments
/// * `py` (Python) : Token PyO3.
/// * `json_file_path` (&str) : Path to the JSON file.
/// * `progress_callback` (Option<PyObject>) : Callback for progress in bytes read.
/// * `total_items_callback` (Option<PyObject>) : Callback for the total size in bytes.
/// * `prefix_callback` (Option<PyObject>) : Prefix callback.
/// * `item_type_callback` (Option<PyObject>) : Item type callback ("bytes").
///
/// # Returns
/// * `PyResult<Vec<String>>` : A list of raw spectra as strings.
pub fn load_spectrum_list_json(
    py: Python,
    json_file_path: &str,
    progress_callback: Option<PyObject>,
    total_items_callback: Option<PyObject>,
    prefix_callback: Option<PyObject>,
    item_type_callback: Option<PyObject>,
) -> PyResult<Vec<String>> {
    let file_hash = generate_file_hash(json_file_path);
    let path = Path::new(json_file_path);
    let filename = path.file_name().unwrap_or_default().to_string_lossy().to_string();

    let total_bytes = std::fs::metadata(json_file_path).map(|m| m.len()).unwrap_or(0);
    // Progress in bytes: the interface and the command line show it in MB / GB and MB/s / GB/s
    let total_size = std::cmp::max(1, total_bytes);

    if let Some(cb) = &total_items_callback { let _ = cb.call1(py, (total_size, 0)); }
    if let Some(cb) = &prefix_callback { let _ = cb.call1(py, (format!("loading [{}]:", filename),)); }
    if let Some(cb) = &item_type_callback { let _ = cb.call1(py, ("bytes",)); }

    let file = File::open(json_file_path)?;
    let mut reader = BufReader::with_capacity(1024 * 1024 * 4, file);
    let mut spectrum_list = Vec::new();

    let mut depth = 0;
    let mut in_string = false;
    let mut escaped = false;
    let mut buffer = Vec::with_capacity(65536);
    let mut total_consumed: u64 = 0;
    let mut last_update = Instant::now();

    let injection_prefix = format!(r#"{{"{}":"{}","{}":"{}","#, super::INJECTED_FILENAME, filename, super::INJECTED_FILEHASH, file_hash);

    loop {
        crate::stop::check()?; // stop requested (stop.rs)
        let buf = match reader.fill_buf() {
            Ok(b) => b,
            Err(e) => return Err(pyo3::exceptions::PyIOError::new_err(e.to_string())),
        };
        if buf.is_empty() { break; }

        let mut consumed = 0;

        for &b in buf {
            consumed += 1;
            if depth > 0 || b == b'{' { buffer.push(b); }

            if in_string {
                if escaped { escaped = false; }
                else if b == b'\\' { escaped = true; }
                else if b == b'"' { in_string = false; }
            } else {
                match b {
                    b'"' => in_string = true,
                    b'{' => depth += 1,
                    b'}' => {
                        if depth > 0 {
                            depth -= 1;
                            if depth == 0 {
                                let s = std::str::from_utf8(&buffer).unwrap_or("");
                                if s.starts_with('{') {
                                    let mut injected = String::with_capacity(injection_prefix.len() + s.len());
                                    injected.push_str(&injection_prefix);
                                    injected.push_str(&s[1..]);
                                    spectrum_list.push(injected);
                                }
                                buffer.clear();

                                if last_update.elapsed() >= Duration::from_millis(50) {
                                    let current_size = total_consumed + consumed as u64;
                                    if let Some(cb) = &progress_callback { let _ = cb.call1(py, (current_size,)); }
                                    py.allow_threads(|| std::thread::sleep(Duration::from_millis(1)));
                                    last_update = Instant::now();
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        total_consumed += consumed as u64;
        reader.consume(consumed);
    }
    
    if let Some(cb) = &progress_callback { let _ = cb.call1(py, (total_size,)); }

    Ok(spectrum_list)
}
