// src/complete_from_pubchem_datas.rs
use pyo3::prelude::*;
use rayon::prelude::*;
use crate::spectrum::Spectrum;

/// Completes the spectra with data from PubChem.
///
/// For a Python developer: instead of doing an extremely RAM-hungry `.merge()`
/// with Pandas, we simply iterate over our list of spectra (`iter_mut()`).
/// If the spectrum's INCHIKEY exists in the internal database `compound_db` (already loaded in RAM
/// by `loading_db.rs`), the spectrum is completed without creating a new table (see `fill_from_db`):
/// - NAME: always the database name (reference name, the same for every spectrum of a molecule);
/// - INCHI, SMILES, FORMULA, EXACTMASS, AVERAGEMASS: only if the spectrum field is empty. RDKit has just
///   computed them from the spectrum's structure, consistent with its key; previously, the database
///   overwrote them, and a wrong database row (MoNA CoA: INCHI = "InChI=1") spread to every spectrum.
pub fn complete_from_pubchem_datas(
    py: Python,
    mut spectrum_list: Vec<Spectrum>,
    progress_callback: Option<PyObject>,
    total_items_callback: Option<PyObject>,
    prefix_callback: Option<PyObject>,
    item_type_callback: Option<PyObject>,
) -> PyResult<Vec<Spectrum>> {

    // --- Step 1: Initialization ---
    if let Some(cb) = &prefix_callback { cb.call1(py, ("Enriching data from PubChem:",))?; }
    if let Some(cb) = &item_type_callback { cb.call1(py, ("rows",))?; }

    let total_items = spectrum_list.len();
    if let Some(cb) = &total_items_callback { cb.call1(py, (total_items, 0))?; }

    // --- Step 2: Fetching the internal database (PubChem + ontologies) from the Rust Global State ---
    let state = crate::global_state::STATE.read().unwrap();
    let db = &state.compound_db;

    let columns_to_update = ["INCHI", "SMILES", "FORMULA", "NAME", "EXACTMASS", "AVERAGEMASS"];
    // Column numbers computed once and for all (None if the column does not exist in the database)
    let column_ids: Vec<(&str, Option<usize>)> = columns_to_update.iter().map(|c| (*c, db.column_id(c))).collect();
    let mut processed = 0;
    let chunk_size = 500;

    // --- Step 3: Update loop (Multithreaded) ---
    for chunk in spectrum_list.chunks_mut(chunk_size) {
        crate::stop::check()?; // stop requested (stop.rs)
        py.allow_threads(|| {
            chunk.par_iter_mut().for_each(|spec| {
                let inchikey = spec.metadata.get("INCHIKEY").cloned().unwrap_or_default();

                if !inchikey.is_empty() && inchikey.to_lowercase() != "nan" {
                    if let Some(loc) = db.locate(&inchikey) {
                        for (col, column_id) in &column_ids {
                            if let Some(new_val) = column_id.and_then(|id| db.value(loc, id)) {
                                fill_from_db(&mut spec.metadata, col, new_val);
                            }
                        }
                    }
                }
            });
        });

        processed += chunk.len();
        if let Some(cb) = &progress_callback { cb.call1(py, (processed,))?; }
    }

    if let Some(cb) = &progress_callback { cb.call1(py, (total_items,))?; }

    Ok(spectrum_list)
}

/// Column taken from the database even if the spectrum already has a value.
const ALWAYS_FROM_DB: &[&str] = &["NAME"];

/// Copies a database value into the spectrum: always for NAME, otherwise only if the spectrum field
/// is empty (missing, blank or a written "empty": nan, N/A... per EMPTY_PATTERN). An empty database value is
/// never copied.
fn fill_from_db(metadata: &mut std::collections::HashMap<String, String>, col: &str, db_value: String) {
    if db_value.trim().is_empty() || db_value.to_lowercase() == "nan" {
        return;
    }
    let spectrum_empty = metadata.get(col)
        .map_or(true, |v| crate::globals_vars::EMPTY_PATTERN.is_match(v.trim()));
    if spectrum_empty || ALWAYS_FROM_DB.contains(&col) {
        metadata.insert(col.to_string(), db_value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn name_from_database_rest_only_if_empty() {
        let mut m: HashMap<String, String> = HashMap::new();
        m.insert("NAME".into(), "octanoyl-CoA; (Acyl-CoA); [M+H]+;".into());
        m.insert("INCHI".into(), "InChI=1S/C29H50N7O17P3S/t18-/m1/s1".into());
        m.insert("SMILES".into(), "CCCCCCCC(=O)SCC".into());
        m.insert("FORMULA".into(), "nan".into());
        // Name: the database one replaces the spectrum one
        fill_from_db(&mut m, "NAME", "Octanoyl-CoA".into());
        assert_eq!(m["NAME"], "Octanoyl-CoA");
        // Spectrum structure kept, even if the database has another one (wrong row "InChI=1")
        fill_from_db(&mut m, "INCHI", "InChI=1".into());
        fill_from_db(&mut m, "SMILES", "O=C(SCC)CCCCCCC".into());
        assert_eq!(m["INCHI"], "InChI=1S/C29H50N7O17P3S/t18-/m1/s1");
        assert_eq!(m["SMILES"], "CCCCCCCC(=O)SCC");
        // Empty ("nan") or missing field: filled from the database
        fill_from_db(&mut m, "FORMULA", "C29H50N7O17P3S".into());
        fill_from_db(&mut m, "EXACTMASS", "893.21967".into());
        assert_eq!(m["FORMULA"], "C29H50N7O17P3S");
        assert_eq!(m["EXACTMASS"], "893.21967");
        // Empty database value: nothing changes, even for NAME
        fill_from_db(&mut m, "NAME", "".into());
        fill_from_db(&mut m, "AVERAGEMASS", "nan".into());
        assert_eq!(m["NAME"], "Octanoyl-CoA");
        assert!(!m.contains_key("AVERAGEMASS"));
    }
}
