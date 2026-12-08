// src/normalizer/mod.rs
use std::collections::HashMap;
use serde_json::Value;

/// Global context holding the normalization dictionaries preloaded in RAM.
///
/// For a Python developer: Instead of reading the JSON dictionaries or importing them globally
/// (discouraged/impossible in Rust for "Thread Safety" reasons), we create a
/// structure (`struct`) that holds them all. It is then passed "by reference" (`&context`)
/// to the various normalization functions. It is the equivalent of a configuration class.
pub struct NormalizerContext {
    pub adduct_pos: HashMap<String, String>,
    pub adduct_neg: HashMap<String, String>,
    pub adduct_massdiff_pos: HashMap<String, f64>,
    pub adduct_massdiff_neg: HashMap<String, f64>,
    pub instrument_tree: Value,
}

// Declaration of all the sub-files of this module.
// This is what tells the Rust compiler to include these files in the build.
pub mod values_normalizer;
pub mod normalize_empties;
pub mod repair_mol_descriptors;
pub mod delete_no_smiles_no_inchi;
pub mod normalize_ionization;
pub mod normalize_instruments_and_resolution;
pub mod normalize_adduct;
pub mod normalize_name;
pub mod normalize_collision_energy;
pub mod normalize_ionmode;
pub mod normalize_predicted; // <-- NEW
pub mod normalize_ms_level; // <-- NEW
pub mod normalize_retentiontime; // <-- NEW
pub mod missing_precursormz_re_calculation;
pub mod check_for_bad_adduct;