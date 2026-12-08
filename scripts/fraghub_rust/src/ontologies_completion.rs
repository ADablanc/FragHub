// src/ontologies_completion.rs
use pyo3::prelude::*;
use rayon::prelude::*;
use crate::spectrum::Spectrum;

/// Adds the chemical classes (ClassyFire and NPClassifier) to the spectra.
///
/// For a Python developer: the same ultra-fast logic as for PubChem applies here.
/// No SQL or Pandas joins. A simple `O(1)` lookup in the ontologies
/// dictionary. If the INCHIKEY matches, the chemical class is copied over.
pub fn ontologies_completion_processing(
    py: Python,
    mut spectrum_list: Vec<Spectrum>,
    progress_callback: Option<PyObject>,
    total_items_callback: Option<PyObject>,
    prefix_callback: Option<PyObject>,
    item_type_callback: Option<PyObject>,
) -> PyResult<Vec<Spectrum>> {

    // --- Step 1: Initialization ---
    if let Some(cb) = &prefix_callback { cb.call1(py, ("Updating ontologies:",))?; }
    if let Some(cb) = &item_type_callback { cb.call1(py, ("rows",))?; }

    // Save the column order


    // Unlike your Python code, which simulated the progress with the number of unique keys,
    // we report a real, smooth progress based on the total number of rows.
    let total_items = spectrum_list.len();
    if let Some(cb) = &total_items_callback { cb.call1(py, (total_items, 0))?; }

    // --- Step 2: Fetching the internal database (PubChem + ontologies) from the Rust Global State ---
    let state = crate::global_state::STATE.read().unwrap();
    let db = &state.compound_db;

    let columns_to_update = [
        "CLASSYFIRE_SUPERCLASS", "CLASSYFIRE_CLASS", "CLASSYFIRE_SUBCLASS",
        "NPCLASS_PATHWAY", "NPCLASS_SUPERCLASS", "NPCLASS_CLASS"
    ];
    // Column numbers computed once and for all (None if the column does not exist in the database)
    let column_ids: Vec<(&str, Option<usize>)> = columns_to_update.iter().map(|c| (*c, db.column_id(c))).collect();

    let mut processed = 0;
    let chunk_size = 500;

    // --- Step 3: Update loop (Multithreaded) ---
    for chunk in spectrum_list.chunks_mut(chunk_size) {
        crate::stop::check()?; // stop requested (stop.rs)
        py.allow_threads(|| {
            chunk.par_iter_mut().for_each(|spec| {
                // By default, everything is set to "NOT FOUND" as in your Python code
                for col in &columns_to_update {
                    spec.metadata.insert(col.to_string(), "NOT FOUND".to_string());
                }

                // If we have a valid INCHIKEY, look it up in the database
                let inchikey = spec.metadata.get("INCHIKEY").cloned().unwrap_or_default();

                if !inchikey.is_empty() && inchikey.to_lowercase() != "nan" {
                    if let Some(loc) = db.locate(&inchikey) {
                        for (col, column_id) in &column_ids {
                            if let Some(new_val) = column_id.and_then(|id| db.value(loc, id)) {
                                if !new_val.trim().is_empty() && new_val.to_lowercase() != "nan" {
                                    spec.metadata.insert(col.to_string(), new_val);
                                }
                            }
                        }
                    }
                }
            });
        });

        processed += chunk.len();
        // Progress bar
        if let Some(cb) = &progress_callback { cb.call1(py, (processed,))?; }
    }

    if let Some(cb) = &progress_callback { cb.call1(py, (total_items,))?; }

    Ok(spectrum_list)
}