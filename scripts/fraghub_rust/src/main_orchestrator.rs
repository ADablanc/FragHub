// src/main_orchestrator.rs
use pyo3::prelude::*;
use std::time::SystemTime;
use chrono::Local;

// Import every processing function the orchestrator uses
use crate::parsers::dispatcher::parsing_to_dict_processing;
use crate::splash_generator::generate_splash_processing;
use crate::duplicatas_remover::remove_duplicatas_processing;
use crate::update_checker::check_for_update_processing;
use crate::spectrum_cleaning::spectrum_cleaning_processing;
use crate::rdkit_bridge::process_mols;
use crate::complete_from_pubchem_datas::complete_from_pubchem_datas;
use crate::ontologies_completion::ontologies_completion_processing;
use crate::de_novo_calculation::de_novo_calculation_processing;
use crate::normalize_to_not_found::normalize_to_not_found_processing;

use crate::splitter::master_splitter;

use crate::writers::{writting_csv_processing, writting_msp_processing, writting_json_processing, sending_mzspeclib_processing};
use crate::report::generate_report_processing;
use crate::set_projects::{init_project, reset_updates_for_run};
use crate::deletion_report::DeletionReport;
use crate::mz_correction::mz_correction_processing;

/// The "control tower" of the Rust application.
///
/// For a Python developer: this is the equivalent of the main script (the former `main.py`).
/// This is the exact function the Vue.js interface (through Python) calls when the user clicks "Run".
/// Note how the Python arguments (`parameters_dict`) are extracted and how `check_stop_flag()`
/// is called regularly so the user can cancel the processing cleanly
/// from the interface at any time.
///
/// # Arguments
/// * `py` (Python): GIL access token.
/// * `parameters_dict` (&PyDict): the parameters chosen by the user in the UI.
/// * `progress_callback` (Option<PyObject>): callback for the progress.
/// * `total_items_callback` (Option<PyObject>): callback for the total number of items.
/// * `prefix_callback` (Option<PyObject>): callback for the current step.
/// * `item_type_callback` (Option<PyObject>): callback for the unit (spectra, MB, etc.).
/// * `step_callback` (Option<PyObject>): callback for the log.
/// * `completion_callback` (Option<PyObject>): callback for the end of the process.
/// * `deletion_callback` (Option<PyObject>): callback for the deletion reports.
/// * `stop_flag` (Option<PyObject>): callback (bool) telling whether the user clicked "Stop".
/// * `mzspeclib_sink` (Option<PyObject>): Python object that writes the mzSpecLib files
///   (`mzspeclib_converter.MzSpecLibSink`); used if the `mzspeclib_json` parameter is 1.
///
/// Stopping: besides `stop_flag`, the stop button (`request_stop`) and Ctrl+C (`install_ctrl_c_handler`) raise a
/// shared flag (stop.rs) that every long loop watches: the run stops in less than a second.
/// If the run stops or fails, the output folder is restored exactly as it was before the run (output_guard.rs).
///
/// # Returns
/// * `PyResult<i32>`: 0 if the processing succeeded.
#[pyfunction]
#[pyo3(signature = (parameters_dict, progress_callback=None, total_items_callback=None, prefix_callback=None, item_type_callback=None, step_callback=None, completion_callback=None, deletion_callback=None, stop_flag=None, mzspeclib_sink=None))]
#[allow(clippy::too_many_arguments)]
pub fn main_orchestrator(
    py: Python,
    parameters_dict: &pyo3::Bound<'_, pyo3::types::PyDict>,
    progress_callback: Option<PyObject>,
    total_items_callback: Option<PyObject>,
    prefix_callback: Option<PyObject>,
    item_type_callback: Option<PyObject>,
    step_callback: Option<PyObject>,
    completion_callback: Option<PyObject>,
    deletion_callback: Option<PyObject>,
    stop_flag: Option<PyObject>,
    mzspeclib_sink: Option<PyObject>,
) -> PyResult<i32> {
    crate::stop::reset_stop();
    crate::output_guard::begin();
    let result = run_orchestrator(py, parameters_dict, progress_callback, total_items_callback, prefix_callback, item_type_callback, step_callback, completion_callback, deletion_callback, stop_flag, mzspeclib_sink);
    match &result {
        Ok(_) => crate::output_guard::commit(),
        Err(_) => {
            // Stop or error: output folder restored as it was before the run
            let failed = py.allow_threads(crate::output_guard::rollback);
            for f in failed {
                eprintln!("[FragHub] Output file not restored to its pre-run state : {f}");
            }
        }
    }
    result
}

#[allow(clippy::too_many_arguments)]
fn run_orchestrator(
    py: Python,
    parameters_dict: &pyo3::Bound<'_, pyo3::types::PyDict>,
    progress_callback: Option<PyObject>,
    total_items_callback: Option<PyObject>,
    prefix_callback: Option<PyObject>,
    item_type_callback: Option<PyObject>,
    step_callback: Option<PyObject>,
    completion_callback: Option<PyObject>,
    deletion_callback: Option<PyObject>,
    stop_flag: Option<PyObject>,
    mzspeclib_sink: Option<PyObject>,
) -> PyResult<i32> {

    // Shared flag (stop.rs), and the former Python flag (kept: it also raises the shared flag)
    let check_stop_flag = || -> PyResult<()> {
        crate::stop::check()?;
        if let Some(cb) = &stop_flag {
            let res = cb.call0(py)?;
            if res.is_truthy(py)? {
                crate::stop::request();
                return Err(crate::stop::error());
            }
        }
        Ok(())
    };

    let start_time = SystemTime::now();

    // 1. Initialization
    let output_directory: String = parameters_dict.get_item("output_directory")?.unwrap().extract()?;
    let input_paths_any = parameters_dict.get_item("input_directory")?.unwrap();
    let input_paths: Vec<String> = input_paths_any.extract()?;

    let input_db_names_any = parameters_dict.get_item("input_db_names")?.unwrap();
    let input_db_names: std::collections::HashMap<String, String> = input_db_names_any.extract().unwrap_or_default();

    let reset_updates_val: f64 = parameters_dict.get_item("reset_updates")?.unwrap().extract()?;
    if reset_updates_val == 1.0 {
        // Old content set aside (not deleted): restored if the run stops
        reset_updates_for_run(&output_directory)?;
    }
    init_project(output_directory.clone())?;

    let mut deletion_report = DeletionReport::default();

    check_stop_flag()?;

    // STEP 1: PARSING
    let tuple_res = parsing_to_dict_processing(
        py, input_paths.clone(), input_db_names.clone(),
        progress_callback.clone(), total_items_callback.clone(),
        prefix_callback.clone(), item_type_callback.clone(), step_callback.clone()
    )?;

    check_stop_flag()?;

    let final_msp = tuple_res.0;
    let final_csv = tuple_res.1;
    let final_json = tuple_res.2;
    let final_mgf = tuple_res.3;

    if final_msp.is_empty() && final_csv.is_empty() && final_json.is_empty() && final_mgf.is_empty() {
        if let Some(cb) = &deletion_callback { cb.call1(py, ("No files to process",))?; }
        if let Some(cb) = &completion_callback { cb.call1(py, ("--- TOTAL TIME ... ---",))?; }
        return Ok(0);
    }

    // STEP 2: SPLASH KEY
    py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });
    if let Some(cb) = &step_callback { cb.call1(py, ("Generating SPLASH IDs",))?; }
    py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });

    let final_msp = if !final_msp.is_empty() { generate_splash_processing(py, final_msp, "MSP".to_string(), progress_callback.clone(), total_items_callback.clone(), prefix_callback.clone(), item_type_callback.clone())? } else { final_msp };
    let final_csv = if !final_csv.is_empty() { generate_splash_processing(py, final_csv, "CSV".to_string(), progress_callback.clone(), total_items_callback.clone(), prefix_callback.clone(), item_type_callback.clone())? } else { final_csv };
    let final_json = if !final_json.is_empty() { generate_splash_processing(py, final_json, "JSON".to_string(), progress_callback.clone(), total_items_callback.clone(), prefix_callback.clone(), item_type_callback.clone())? } else { final_json };
    let final_mgf = if !final_mgf.is_empty() { generate_splash_processing(py, final_mgf, "MGF".to_string(), progress_callback.clone(), total_items_callback.clone(), prefix_callback.clone(), item_type_callback.clone())? } else { final_mgf };
    check_stop_flag()?;

    py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(100)); });
    if let Some(cb) = &total_items_callback { cb.call1(py, (1,))?; }
    if let Some(cb) = &prefix_callback { cb.call1(py, ("Merging files (Please wait)...",))?; }
    if let Some(cb) = &progress_callback { cb.call1(py, (0,))?; }
    py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(100)); });

    // Merging into one single PyList
    let mut spectrum_list = Vec::with_capacity(final_msp.len() + final_csv.len() + final_json.len() + final_mgf.len());
    spectrum_list.extend(final_msp);
    spectrum_list.extend(final_csv);
    spectrum_list.extend(final_json);
    spectrum_list.extend(final_mgf);

    if let Some(cb) = &progress_callback { cb.call1(py, (1,))?; }
    py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });

    let ordered_columns_str = vec!["FILENAME", "DATABASE_NAME", "FILEHASH", "PREDICTED", "SPLASH", "SPECTRUMID", "RESOLUTION", "SYNON", "IONIZATION", "MSLEVEL", "FRAGMENTATIONMETHODE", "NAME", "PRECURSORMZ", "EXACTMASS", "AVERAGEMASS", "PRECURSORTYPE", "INSTRUMENTTYPE", "INSTRUMENT", "SMILES", "INCHI", "INCHIKEY", "COLLISIONENERGY", "FORMULA", "RT", "IONMODE", "COMMENT", "ENTROPY", "CLASSYFIRE_SUPERCLASS", "CLASSYFIRE_CLASS", "CLASSYFIRE_SUBCLASS", "NPCLASS_PATHWAY", "NPCLASS_SUPERCLASS", "NPCLASS_CLASS", "NUM PEAKS", "PEAKS_LIST"];
    let ordered_columns: Vec<String> = ordered_columns_str.into_iter().map(|s| s.to_string()).collect();

    // (Duplicate removal was moved after RDKit and the mass correction, see STEP 6.7.)

    // STEP 4: UPDATES
    let mut update = false;
    py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });
    if let Some(cb) = &step_callback { cb.call1(py, ("Checking for Updates",))?; }
    py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });

    let tuple_up = check_for_update_processing(
        py, spectrum_list, output_directory.clone(), ordered_columns.clone(), reset_updates_val != 1.0,
        progress_callback.clone(), total_items_callback.clone(), prefix_callback.clone(), item_type_callback.clone()
    )?;
    spectrum_list = tuple_up.0;
    let update_temp: bool = tuple_up.1;
    let deleted_count_up = tuple_up.2;
    {
        
        deletion_report.previously_cleaned = deleted_count_up;
    }
    if let Some(cb) = &deletion_callback { cb.call1(py, (format!("previously cleaned: {}", deleted_count_up),))?; }
    check_stop_flag()?;

    if !spectrum_list.is_empty() {
        if update_temp { update = true; }
        if reset_updates_val == 1.0 { update = false; }

        // STEP 5: CLEANING
        py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });
        if let Some(cb) = &step_callback { cb.call1(py, ("Cleaning Spectrums",))?; }
        py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });

        // Convert parameters to native map
        let mut params_f64 = std::collections::HashMap::new();
        for (k, v) in parameters_dict.iter() {
            if let Ok(key_str) = k.extract::<String>() {
                if let Ok(val_float) = v.extract::<f64>() {
                    params_f64.insert(key_str, val_float);
                }
            }
        }

        spectrum_list = spectrum_cleaning_processing(
            // std::mem::take: the list itself is passed (it is replaced right after by the result),
            // instead of a full copy of every spectrum that was then freed.
            py, std::mem::take(&mut spectrum_list), output_directory.clone(), ordered_columns.clone(), &mut deletion_report, &params_f64, update,
            progress_callback.clone(), total_items_callback.clone(), prefix_callback.clone(), item_type_callback.clone()
        )?;

        // ---> DELETION CALLBACK BLOCK (AS IN PYTHON) <---
        if let Some(cb) = &deletion_callback {
            let report = &deletion_report;
            let msg = format!(
                "\n                No peaks list: {}\n                No smiles, no inchi, no inchikey: {}\n                No precursor mz: {}\n                No or bad adduct: {}\n                Low entropy score: {}\n                Minimum peaks not required: {}\n                All peaks above precursor mz: {}\n                No peaks in mz range: {}\n                Minimum high peaks not required: {}\n                ",
                report.no_peaks_list,
                report.no_smiles_no_inchi_no_inchikey,
                report.no_precursor_mz,
                report.no_or_bad_adduct, // Included here
                report.low_entropy_score,
                report.minimum_peaks_not_requiered,
                report.all_peaks_above_precursor_mz,
                report.no_peaks_in_mz_range,
                report.minimum_high_peaks_not_requiered
            );
            cb.call1(py, (msg,))?;
        }

        if spectrum_list.is_empty() {
            if let Some(cb) = &deletion_callback { cb.call1(py, ("No spectrums to process after cleaning",))?; }
            return Ok(0);
        }
        check_stop_flag()?;

        // STEP 6: MOLS DERIVATIONS (RDKit in Rust)
        py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });
        if let Some(cb) = &step_callback { cb.call1(py, ("RDKit Derivation and Mass Calculation",))?; }
        py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });

        spectrum_list = process_mols(
            py, spectrum_list, &output_directory, &mut deletion_report, update,
            progress_callback.clone(), total_items_callback.clone(), prefix_callback.clone(), item_type_callback.clone()
        )?;

        // ---> MOLS UPDATE (AS IN PYTHON) <---
        if let Some(cb) = &deletion_callback {
            let report = &deletion_report;
            cb.call1(py, (format!("No smiles, no inchi, no inchikey (updated): {}", report.no_smiles_no_inchi_no_inchikey),))?;
        }

        check_stop_flag()?;

        // STEP 6.5: MASS & ADDUCT CORRECTION
        py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });
        if let Some(cb) = &step_callback { cb.call1(py, ("Mass & Adduct Correction",))?; }
        py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });

        // low_resolution_ms2 and ms2_chemical_crash_test filters: active if not given
        // (same behaviour as before these settings existed)
        let low_resolution: f64 = parameters_dict.get_item("low_resolution_ms2")?.map(|v| v.extract().unwrap_or(1.0)).unwrap_or(1.0);
        let crash_test: f64 = parameters_dict.get_item("ms2_chemical_crash_test")?.map(|v| v.extract().unwrap_or(1.0)).unwrap_or(1.0);
        spectrum_list = mz_correction_processing(
            py, spectrum_list, &mut deletion_report, &output_directory, &ordered_columns, update, low_resolution == 1.0, crash_test == 1.0,
            progress_callback.clone(), total_items_callback.clone(), prefix_callback.clone(), item_type_callback.clone()
        )?;

        if let Some(cb) = &deletion_callback {
            let report = &deletion_report;
            cb.call1(py, (format!("Deleted by mz mismatch (NO_MATCH): {}", report.no_or_bad_adduct),))?;
        }

        check_stop_flag()?;

        // STEP 6.7: DUPLICATAS (SPLASH + INCHIKEY)
        // After cleaning, RDKit and the mass correction: the InChIKey has then been repaired or computed
        // by RDKit, and only valid spectra are compared. Before (right after the SPLASH computation),
        // spectra without an InChIKey in the file were never deduplicated, and the kept duplicate
        // could be deleted afterwards while its twin, already discarded, would have been kept.
        py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });
        if let Some(cb) = &step_callback { cb.call1(py, ("Removing Duplicates",))?; }
        py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });

        let tuple_dup = remove_duplicatas_processing(
            py, spectrum_list, output_directory.clone(), ordered_columns.clone(), reset_updates_val != 1.0,
            progress_callback.clone(), total_items_callback.clone(), prefix_callback.clone(), item_type_callback.clone()
        )?;
        spectrum_list = tuple_dup.0;
        deletion_report.duplicatas_removed = tuple_dup.1;
        if let Some(cb) = &deletion_callback { cb.call1(py, (format!("duplicatas removed: {}", tuple_dup.1),))?; }
        check_stop_flag()?;

        // STEP 7: PUBCHEM
        py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });
        if let Some(cb) = &step_callback { cb.call1(py, ("Completing from PubChem Datas",))?; }
        py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });

        spectrum_list = complete_from_pubchem_datas(
            py, spectrum_list, progress_callback.clone(), total_items_callback.clone(), prefix_callback.clone(), item_type_callback.clone()
        )?;
        check_stop_flag()?;

        // STEP 8: ONTOLOGIES
        py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });
        if let Some(cb) = &step_callback { cb.call1(py, ("Ontologies Completion",))?; }
        py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });

        spectrum_list = ontologies_completion_processing(
            py, spectrum_list, progress_callback.clone(), total_items_callback.clone(), prefix_callback.clone(), item_type_callback.clone()
        )?;
        check_stop_flag()?;

        // STEP 9: DE NOVO
        let calculate_de_novo: f64 = parameters_dict.get_item("calculate_de_novo")?.map(|v| v.extract().unwrap_or(0.0)).unwrap_or(0.0);
        if calculate_de_novo == 1.0 {
            py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });
            if let Some(cb) = &step_callback { cb.call1(py, ("De Novo Calculations",))?; }
            py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });

            spectrum_list = de_novo_calculation_processing(
                py, spectrum_list, &params_f64, progress_callback.clone(), total_items_callback.clone(), prefix_callback.clone(), item_type_callback.clone()
            )?;

            if let Some(cb) = &deletion_callback {
                let report = &deletion_report;
                let msg = format!(
                    "Low resolution MS2: {}\n                MS2 chemical crash (De Novo): {}",
                    report.low_resolution_ms2,
                    report.ms2_chemical_crash
                );
                cb.call1(py, (msg,))?;
            }

            check_stop_flag()?;
        }

        spectrum_list = normalize_to_not_found_processing(py, spectrum_list)?;

        // STEP 10: SPLITTING
        py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });
        if let Some(cb) = &step_callback { cb.call1(py, ("Splitting Spectrums",))?; }
        py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });

        let libs = master_splitter(
            py,
            spectrum_list,
            progress_callback.clone(),
            total_items_callback.clone(),
            prefix_callback.clone(),
            item_type_callback.clone()
        )?;

        // The full list is given to the sorting (moved, not copied): before, it was copied into the tables and then
        // freed, hence a memory peak with both at the same time.

        // 12 libraries: POS / NEG × LC / GC / DI × experimental / in silico (splitter::Libraries)

        check_stop_flag()?;

        // STEP 11: MSP / CSV / JSON
        // The tables are passed by reference (&) to the writing functions, which only read them:
        // before, each function received a full copy (.clone()), hence a memory peak.
        // The MSP text is built while writing (writers/msp_writer.rs): it is no longer prepared in advance
        // for every spectrum (« Converting CSV to MSP » step removed).
        let msp_val: f64 = parameters_dict.get_item("msp")?.map(|v| v.extract().unwrap_or(0.0)).unwrap_or(0.0);
        check_stop_flag()?;

        let csv_val: f64 = parameters_dict.get_item("csv")?.map(|v| v.extract().unwrap_or(0.0)).unwrap_or(0.0);
        if csv_val == 1.0 {
            py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });
            if let Some(cb) = &step_callback { cb.call1(py, ("Writing CSV",))?; }
            py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });

            writting_csv_processing(py, &libs, ordered_columns.clone(), &output_directory, update, progress_callback.clone(), total_items_callback.clone(), prefix_callback.clone(), item_type_callback.clone())?;
        }

        if msp_val == 1.0 {
            py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });
            if let Some(cb) = &step_callback { cb.call1(py, ("Writing MSP",))?; }
            py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });

            writting_msp_processing(py, &libs, &output_directory, update, progress_callback.clone(), total_items_callback.clone(), prefix_callback.clone(), item_type_callback.clone())?;
        }

        let json_val: f64 = parameters_dict.get_item("json")?.map(|v| v.extract().unwrap_or(0.0)).unwrap_or(0.0);
        if json_val == 1.0 {
            py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });
            if let Some(cb) = &step_callback { cb.call1(py, ("Writing JSON",))?; }
            py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });

            writting_json_processing(py, update, &libs, ordered_columns.clone(), &output_directory, progress_callback.clone(), total_items_callback.clone(), prefix_callback.clone(), item_type_callback.clone())?;


        }

        // mzSpecLib: spectra sent in batches to Python, which writes them with the mzspeclib library
        // (no longer depends on the MSP files)
        let mzspeclib_val: f64 = parameters_dict.get_item("mzspeclib_json")?.map(|v| v.extract().unwrap_or(0.0)).unwrap_or(0.0);
        if mzspeclib_val == 1.0 {
            if let Some(sink) = &mzspeclib_sink {
                py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });
                if let Some(cb) = &step_callback { cb.call1(py, ("Writing mzSpecLib JSON",))?; }
                py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });

                sending_mzspeclib_processing(py, update, &libs, &ordered_columns, &output_directory, sink, &check_stop_flag, progress_callback.clone(), total_items_callback.clone(), prefix_callback.clone(), item_type_callback.clone())?;
            }
        }

        if let Some(cb) = &deletion_callback {
            let report = &deletion_report;
            // Every counter, like the total of the HTML report (report.rs). Before, the deletions of the
            // « Mass & Adduct Correction » step (low-resolution MS2, chemical check of the fragments) were missing.
            let total_deletions = report.duplicatas_removed + report.previously_cleaned + report.no_peaks_list + report.no_smiles_no_inchi_no_inchikey + report.no_precursor_mz + report.no_or_bad_adduct + report.low_entropy_score + report.minimum_peaks_not_requiered + report.all_peaks_above_precursor_mz + report.no_peaks_in_mz_range + report.minimum_high_peaks_not_requiered + report.low_resolution_ms2 + report.ms2_chemical_crash;
            cb.call1(py, (format!("Total deletions: {}", total_deletions),))?;
        }

        // STEP 12: REPORT
        py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });
        if let Some(cb) = &step_callback { cb.call1(py, ("Generating Report",))?; }
        py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(10)); });

        let current_datetime = Local::now().format("%d_%m_%Y__%H_%M_%S").to_string();
        let report_filename = format!("report_{}.html", current_datetime);
        let report_path = std::path::Path::new(&output_directory).join(&report_filename);
        let final_report_path_str = report_path.to_string_lossy().to_string();
        
        let elapsed_for_report = start_time.elapsed().unwrap().as_secs();
        let hours_r = elapsed_for_report / 3600;
        let mins_r = (elapsed_for_report % 3600) / 60;
        let secs_r = elapsed_for_report % 60;
        let total_time_str = format!("{:02}:{:02}:{:02}", hours_r, mins_r, secs_r);

        generate_report_processing(py, output_directory, current_datetime, total_time_str, &params_f64, &input_paths, &input_db_names, &deletion_report, &libs)?;

        if let Some(cb) = &completion_callback {
            let elapsed = start_time.elapsed().unwrap().as_secs();
            let hours = elapsed / 3600;
            let mins = (elapsed % 3600) / 60;
            let secs = elapsed % 60;
            cb.call1(py, (format!("--- TOTAL TIME: {:02}:{:02}:{:02} ---", hours, mins, secs), final_report_path_str))?;
        }

    } else {
        if let Some(cb) = &completion_callback {
            cb.call1(py, ("Process stopped by user", ""))?;
        }
    }

    Ok(0)
}