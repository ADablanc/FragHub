use once_cell::sync::Lazy;
use std::collections::HashMap;
use std::sync::RwLock;
use crate::compound_db::CompoundDb;

/// Global application state stored in RAM.
///
/// For a Python developer: in Python, one would simply define global variables.
/// In Rust, mutable global variables are forbidden by default (very dangerous with multithreading).
/// So `Lazy` (initialization on first call) and `RwLock`
/// (Read-Write Lock) are used to make sure several cores can read the RAM
/// simultaneously and safely.
pub struct GlobalState {
    /// Internal compound database (PubChem + ClassyFire + NPClassifier), indexed by INCHIKEY.
    /// Compact format: see compound_db.rs (≈ 3 GB instead of ≈ 14 GB).
    pub compound_db: CompoundDb,
    pub adduct_dict_pos: HashMap<String, String>,
    pub adduct_massdiff_dict_pos: HashMap<String, f64>,
    pub adduct_dict_neg: HashMap<String, String>,
    pub adduct_massdiff_dict_neg: HashMap<String, f64>,
    pub keys_dict: HashMap<String, String>,
    pub keys_list: Vec<String>,
    pub instrument_tree: serde_json::Value,
    /// Version and DOI of the internal database, read from datas/internal_database.json (shown in the HTML report)
    pub internal_db_version: String,
    pub internal_db_doi: String,
}

impl GlobalState {
    pub fn new() -> Self {
        GlobalState {
            compound_db: CompoundDb::default(),
            adduct_dict_pos: HashMap::new(),
            adduct_massdiff_dict_pos: HashMap::new(),
            adduct_dict_neg: HashMap::new(),
            adduct_massdiff_dict_neg: HashMap::new(),
            keys_dict: HashMap::new(),
            keys_list: vec![
                "FILENAME".to_string(), "FILEHASH".to_string(), "PREDICTED".to_string(), "SPLASH".to_string(),
                "SPECTRUMID".to_string(), "RESOLUTION".to_string(), "SYNON".to_string(), "IONIZATION".to_string(),
                "MSLEVEL".to_string(), "FRAGMENTATIONMETHODE".to_string(), "NAME".to_string(), "PRECURSORMZ".to_string(),
                "EXACTMASS".to_string(), "AVERAGEMASS".to_string(), "PRECURSORTYPE".to_string(), "INSTRUMENTTYPE".to_string(),
                "INSTRUMENT".to_string(), "SMILES".to_string(), "INCHI".to_string(), "INCHIKEY".to_string(),
                "COLLISIONENERGY".to_string(), "FORMULA".to_string(), "RT".to_string(), "IONMODE".to_string(),
                "COMMENT".to_string(), "ENTROPY".to_string(), "CLASSYFIRE_SUPERCLASS".to_string(), "CLASSYFIRE_CLASS".to_string(),
                "CLASSYFIRE_SUBCLASS".to_string(), "NPCLASS_PATHWAY".to_string(), "NPCLASS_SUPERCLASS".to_string(),
                "NPCLASS_CLASS".to_string(), "NUM PEAKS".to_string(), "PEAKS_LIST".to_string(),
                // Internal key, never written: other fields describing the instrument (MoNA « mass analyzer »,
                // « chromatography type »...), read by normalize_instruments_and_resolution then removed
                crate::globals_vars::INSTRUMENT_HINTS_KEY.to_string(),
                // Internal key, never written: fields that can tell a spectrum is in silico (origin, tags and
                // MoNA library), read by normalize_predicted then removed
                crate::globals_vars::IN_SILICO_HINTS_KEY.to_string()
            ],
            instrument_tree: serde_json::Value::Null,
            internal_db_version: String::new(),
            internal_db_doi: String::new(),
        }
    }
}

pub static STATE: Lazy<RwLock<GlobalState>> = Lazy::new(|| RwLock::new(GlobalState::new()));
