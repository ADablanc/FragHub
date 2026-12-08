// src/loaders/mgf_loader.rs
//! Reads MGF files.
use pyo3::prelude::*;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::time::{Duration, Instant};
use regex::Regex;

use super::generate_file_hash;

// ----------------------------------------------------------------------
// MGF FORMAT
// ----------------------------------------------------------------------
/// RUST NATIVE MGF LOADER
///
/// # Arguments
/// * `py` (Python) : Token PyO3.
/// * `mgf_file_path` (&str) : Path to the MGF file.
/// * `progress_callback` (Option<PyObject>) : Callback for progress in bytes read.
/// * `total_items_callback` (Option<PyObject>) : Callback for the total size in bytes.
/// * `prefix_callback` (Option<PyObject>) : Prefix callback.
/// * `item_type_callback` (Option<PyObject>) : Item type callback ("bytes").
///
/// # Returns
/// * `PyResult<Vec<String>>` : A list of raw spectra as strings.
pub fn load_spectrum_list_from_mgf(
    py: Python,
    mgf_file_path: &str,
    progress_callback: Option<PyObject>,
    total_items_callback: Option<PyObject>,
    prefix_callback: Option<PyObject>,
    item_type_callback: Option<PyObject>,
) -> PyResult<Vec<String>> {
    let file_hash = generate_file_hash(mgf_file_path);
    let path = Path::new(mgf_file_path);
    let filename = path.file_name().unwrap_or_default().to_string_lossy().to_string();

    let total_bytes = std::fs::metadata(mgf_file_path).map(|m| m.len()).unwrap_or(0);
    // Progress in bytes: the interface and the command line show it in MB / GB and MB/s / GB/s
    let total_size = std::cmp::max(1, total_bytes);

    if let Some(cb) = &total_items_callback { let _ = cb.call1(py, (total_size, 0)); }
    if let Some(cb) = &prefix_callback { let _ = cb.call1(py, (format!("loading [{}]:", filename),)); }
    if let Some(cb) = &item_type_callback { let _ = cb.call1(py, ("bytes",)); }

    let file = File::open(mgf_file_path)?;
    let mut reader = BufReader::with_capacity(1024 * 1024 * 4, file);
    let mut spectrum_list = Vec::new();
    let mut buffer = vec![format!("FILENAME={}", filename)];
    let mut total_consumed: u64 = 0;
    let mut last_update = Instant::now();

    let re = Regex::new(r"(?i)FILENAME=.*\n").unwrap();
    let replacement = format!("FILENAME={}\nFILEHASH={}\n", filename, file_hash);

    let mut line = String::with_capacity(1024);
    loop {
        crate::stop::check()?; // stop requested (stop.rs)
        line.clear();
        let bytes_read = reader.read_line(&mut line)?;
        if bytes_read == 0 { break; }
        total_consumed += bytes_read as u64;

        let trimmed = line.trim();
        if trimmed == "END IONS" {
            if !buffer.is_empty() {
                let spectrum = buffer.join("\n") + "\n";
                let replaced = re.replace(&spectrum, replacement.as_str()).to_string();
                spectrum_list.push(replaced.trim_end().to_string());
                buffer.clear();
                buffer.push(format!("FILENAME={}", filename));

                if last_update.elapsed() >= Duration::from_millis(50) {
                    let current_size = total_consumed;
                    if let Some(cb) = &progress_callback { let _ = cb.call1(py, (current_size,)); }
                    py.allow_threads(|| std::thread::sleep(Duration::from_millis(1)));
                    last_update = Instant::now();
                }
            }
        } else if !trimmed.is_empty() {
            // Empty lines are skipped: some files put them between peaks; previously, peak reading
            // stopped at the first empty line (the following peaks were lost).
            buffer.push(trimmed.to_string());
        }
    }

    if let Some(cb) = &progress_callback { let _ = cb.call1(py, (total_size,)); }

    Ok(spectrum_list)
}
