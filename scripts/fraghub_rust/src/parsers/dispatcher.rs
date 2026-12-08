// src/parsers/dispatcher.rs
use pyo3::prelude::*;
use rayon::prelude::*;

use crate::loaders::{load_spectrum_list_json, load_spectrum_list_json_2, load_spectrum_list_from_msp, load_spectrum_list_from_mgf};
use crate::parsers::json_parser::json_to_dict_processing;
use crate::parsers::msp_parser::msp_to_dict_processing;
use crate::parsers::mgf_parser::mgf_to_dict_processing;
use crate::parsers::csv_parser::load_and_parse_csv;
use crate::spectrum::Spectrum;

/// Main parsing orchestrator. Routes files to the right parser (JSON, MSP, MGF, CSV).
///
/// For a Python developer: this is the "conductor" function. It extracts the global state 
/// (dictionary keys), sorts the files by extension, then launches the right multi-threaded
/// parsing routines. Note the use of `py.allow_threads(...)`, which releases the GIL
/// so that the graphical interface (Python/Electron) does not block (freeze) during processing.
///
/// # Arguments
/// * `py` (Python) : Token for access to the Python GIL (provided by PyO3).
/// * `input_paths` (Vec<String>) : List of absolute paths to the files to process.
/// * `progress_callback` (Option<PyObject>) : Callback for overall progress.
/// * `total_items_callback` (Option<PyObject>) : Callback giving the total number of items.
/// * `prefix_callback` (Option<PyObject>) : Callback to update the UI text message.
/// * `item_type_callback` (Option<PyObject>) : Callback to specify the type of item processed.
/// * `step_callback` (Option<PyObject>) : Callback giving the current step.
///
/// # Returns
/// * `PyResult<(Vec<Spectrum>, Vec<Spectrum>, Vec<Spectrum>, Vec<Spectrum>)>` : A tuple of 4 lists
///   of spectra matching the 4 file formats (MSP, CSV, JSON, MGF).
/// Gives back the extra space reserved after reading (values unchanged): the peak list is filled peak by
/// peak and keeps up to twice the space needed; the spectra read stay together in memory until
/// cleaning (this is the memory peak of a run).
fn shrink_spectra(py: Python, spectra: &mut [Spectrum]) {
    py.allow_threads(|| {
        spectra.par_iter_mut().for_each(|spec| {
            spec.peaks.shrink_to_fit();
            for value in spec.metadata.values_mut() {
                value.shrink_to_fit();
            }
            spec.metadata.shrink_to_fit();
        });
    });
}

pub fn parsing_to_dict_processing(
    py: Python,
    input_paths: Vec<String>,
    input_db_names: std::collections::HashMap<String, String>,
    progress_callback: Option<PyObject>,
    total_items_callback: Option<PyObject>,
    prefix_callback: Option<PyObject>,
    item_type_callback: Option<PyObject>,
    step_callback: Option<PyObject>,
) -> PyResult<(Vec<Spectrum>, Vec<Spectrum>, Vec<Spectrum>, Vec<Spectrum>)> {

    let (keys_dict, keys_list) = {
        let state = crate::global_state::STATE.read().unwrap();
        (state.keys_dict.clone(), state.keys_list.clone())
    };

    let mut final_json = Vec::new();
    let mut final_msp = Vec::new();
    let mut final_mgf = Vec::new();

    let mut json_files = Vec::new();
    let mut msp_files = Vec::new();
    let mut mgf_files = Vec::new();
    let mut csv_files = Vec::new();

    // Sort files by extension, ignoring case (".MSP", ".Mgf"...: the Python
    // script accepts them, so they must be read here too). ".jsonl": one JSON spectrum per line.
    for path in input_paths {
        let lower = path.to_lowercase();
        if lower.ends_with(".json") || lower.ends_with(".jsonl") { json_files.push(path); }
        else if lower.ends_with(".msp") { msp_files.push(path); }
        else if lower.ends_with(".mgf") { mgf_files.push(path); }
        else if lower.ends_with(".csv") { csv_files.push(path); }
    }

    // ======================================================
    // JSON PROCESSING
    // ======================================================
    if !json_files.is_empty() {
        py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });
        if let Some(cb) = &step_callback { let _ = cb.call1(py, ("-- PARSING JSON TO DICT --",)); }

        for file in json_files {
            let db_name = input_db_names.get(&file).cloned().unwrap_or_else(|| "Unknown".to_string());
            // .jsonl: read directly line by line; .json: array, and line by line if it is not an array
            let rust_strings = if file.to_lowercase().ends_with(".jsonl") {
                load_spectrum_list_json_2(py, &file, progress_callback.clone(), total_items_callback.clone(), prefix_callback.clone(), item_type_callback.clone())?
            } else {
                match load_spectrum_list_json(py, &file, progress_callback.clone(), total_items_callback.clone(), prefix_callback.clone(), item_type_callback.clone()) {
                    Ok(t) => t,
                    Err(e) if crate::stop::requested() => return Err(e),
                    Err(_) => load_spectrum_list_json_2(py, &file, progress_callback.clone(), total_items_callback.clone(), prefix_callback.clone(), item_type_callback.clone())?,
                }
            };

            let mut dict_list = json_to_dict_processing(py, rust_strings, keys_dict.clone(), keys_list.clone(), db_name, progress_callback.clone(), total_items_callback.clone(), prefix_callback.clone(), item_type_callback.clone())?;
            shrink_spectra(py, &mut dict_list);

            final_json.extend(dict_list);
        }
    }

    // ======================================================
    // MSP PROCESSING
    // ======================================================
    if !msp_files.is_empty() {
        py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });
        if let Some(cb) = &step_callback { let _ = cb.call1(py, ("-- PARSING MSP TO DICT --",)); }

        for file in msp_files {
            let db_name = input_db_names.get(&file).cloned().unwrap_or_else(|| "Unknown".to_string());
            let rust_strings = load_spectrum_list_from_msp(py, &file, progress_callback.clone(), total_items_callback.clone(), prefix_callback.clone(), item_type_callback.clone())?;
            let mut dict_list = msp_to_dict_processing(py, rust_strings, keys_dict.clone(), keys_list.clone(), db_name, progress_callback.clone(), total_items_callback.clone(), prefix_callback.clone(), item_type_callback.clone())?;
            shrink_spectra(py, &mut dict_list);

            final_msp.extend(dict_list);
        }
    }

    // ======================================================
    // MGF PROCESSING
    // ======================================================
    if !mgf_files.is_empty() {
        py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });
        if let Some(cb) = &step_callback { let _ = cb.call1(py, ("-- PARSING MGF TO DICT --",)); }

        for file in mgf_files {
            let db_name = input_db_names.get(&file).cloned().unwrap_or_else(|| "Unknown".to_string());
            let spectra = load_spectrum_list_from_mgf(py, &file, progress_callback.clone(), total_items_callback.clone(), prefix_callback.clone(), item_type_callback.clone())?;
            let mut dict_list = mgf_to_dict_processing(py, spectra, keys_dict.clone(), keys_list.clone(), db_name, progress_callback.clone(), total_items_callback.clone(), prefix_callback.clone(), item_type_callback.clone())?;
            shrink_spectra(py, &mut dict_list);
            final_mgf.extend(dict_list);
        }
    }

    // ======================================================
    // CSV PROCESSING
    // ======================================================
    let mut final_csv = Vec::new();
    if !csv_files.is_empty() {
        py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });
        if let Some(cb) = &step_callback { let _ = cb.call1(py, ("-- PARSING CSV TO DICT --",)); }

        final_csv = load_and_parse_csv(py, csv_files, keys_dict, keys_list, input_db_names, progress_callback, total_items_callback, prefix_callback, item_type_callback)?;
        shrink_spectra(py, &mut final_csv);
    }

    Ok((final_msp, final_csv, final_json, final_mgf))
}
