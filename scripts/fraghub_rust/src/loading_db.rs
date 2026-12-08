use pyo3::prelude::*;
use std::collections::HashMap;
use std::fs;
use csv::ReaderBuilder;
use std::path::Path;
use crate::global_state::STATE;
use crate::compound_db::CompoundDb;

/// Entry point for loading the databases from Python.
///
/// For a Python developer: this function is called at startup of the Electron/Python app.
/// It fills the global `STATE` dictionary (the RAM cache).
#[pyfunction]
pub fn load_internal_databases(_py: Python, base_dir: &str) -> PyResult<()> {
    let base_path = Path::new(base_dir);

    // 1 and 2. PubChem + ontologies (ClassyFire, NPClassifier): a single set of parquet files,
    // kept in RAM in a compact format and indexed by INCHIKEY (see compound_db.rs).
    let ontologies_parquet_path = base_path.join("datas").join("internal_databases.parquet");
    let compound_db = CompoundDb::load(&ontologies_parquet_path, "INCHIKEY");

    // 3. Adducts
    let adduct_file_path = base_path.join("datas").join("adduct_to_convert.csv");
    let mut adduct_dict_pos = HashMap::new();
    let mut adduct_massdiff_dict_pos = HashMap::new();
    let mut adduct_dict_neg = HashMap::new();
    let mut adduct_massdiff_dict_neg = HashMap::new();

    if let Ok(mut rdr) = ReaderBuilder::new().delimiter(b';').from_path(&adduct_file_path) {
        if let Ok(headers) = rdr.headers() {
            let headers = headers.clone();
            let mut idx_known = 0; let mut idx_default = 1; let mut idx_massdiff = 2; let mut idx_ionmode = 3;
            for (i, h) in headers.iter().enumerate() {
                match h {
                    "known_adduct" => idx_known = i,
                    "fraghub_default" => idx_default = i,
                    "massdiff" => idx_massdiff = i,
                    "ionmode" => idx_ionmode = i,
                    _ => {}
                }
            }
            for result in rdr.records() {
                if let Ok(record) = result {
                    let known = record.get(idx_known).unwrap_or("").to_string();
                    let default = record.get(idx_default).unwrap_or("").to_string();
                    let massdiff_str = record.get(idx_massdiff).unwrap_or("0.0");
                    let massdiff: f64 = massdiff_str.parse().unwrap_or(0.0);
                    let ionmode = record.get(idx_ionmode).unwrap_or("");
                    let standard_known = crate::normalizer::normalize_adduct::standardize_adduct_key(&known);
                    if ionmode == "positive" {
                        // Only the standardized version is inserted.
                        // "or_insert" guarantees that the FIRST line read from the CSV is kept.
                        adduct_dict_pos.entry(standard_known).or_insert(default.clone());
                        adduct_massdiff_dict_pos.entry(default.clone()).or_insert(massdiff);
                    } else if ionmode == "negative" {
                        adduct_dict_neg.entry(standard_known).or_insert(default.clone());
                        adduct_massdiff_dict_neg.entry(default.clone()).or_insert(massdiff);
                    }
                }
            }
        }
    }

    // 4. Keys
    let keys_file_path = base_path.join("datas").join("key_to_convert.csv");
    let mut keys_dict = HashMap::new();
    if let Ok(mut rdr) = ReaderBuilder::new().delimiter(b';').from_path(&keys_file_path) {
        if let Ok(headers) = rdr.headers() {
            let headers = headers.clone();
            let mut idx_known = 0; let mut idx_default = 1;
            for (i, h) in headers.iter().enumerate() {
                match h {
                    "known_synonym" => idx_known = i,
                    "fraghub_default" => idx_default = i,
                    _ => {}
                }
            }
            for result in rdr.records() {
                if let Ok(record) = result {
                    let known = record.get(idx_known).unwrap_or("").to_string();
                    let default = record.get(idx_default).unwrap_or("").to_uppercase();
                    keys_dict.insert(known, default);
                }
            }
        }
    }

    // 5. Instrument tree
    let instrument_tree_path = base_path.join("datas").join("instruments_tree.json");
    let instrument_tree: serde_json::Value = if let Ok(content) = fs::read_to_string(&instrument_tree_path) {
        serde_json::from_str(&content).unwrap_or(serde_json::Value::Null)
    } else {
        serde_json::Value::Null
    };

    // Update global state
    // Database version and DOI (reference datas/internal_database.json), for the HTML report; empty if missing
    let reference: serde_json::Value = fs::read_to_string(base_path.join("datas").join("internal_database.json"))
        .ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(serde_json::Value::Null);
    let text_of = |key: &str| reference.get(key).and_then(|v| v.as_str()).unwrap_or("").to_string();

    if let Ok(mut state) = STATE.write() {
        state.internal_db_version = text_of("version");
        state.internal_db_doi = text_of("doi");
        state.compound_db = compound_db;
        state.adduct_dict_pos = adduct_dict_pos;
        state.adduct_massdiff_dict_pos = adduct_massdiff_dict_pos;
        state.adduct_dict_neg = adduct_dict_neg;
        state.adduct_massdiff_dict_neg = adduct_massdiff_dict_neg;
        state.keys_dict = keys_dict;
        state.instrument_tree = instrument_tree;
    }

    Ok(())
}
