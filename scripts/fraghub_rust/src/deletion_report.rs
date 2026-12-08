// src/deletion_report.rs

/// Structure counting the deletion reasons of invalid spectra.
///
/// For a Python developer: instead of carrying a dictionary around for the counters
/// (which would require hashing keys at each increment, slowing the program down),
/// a strongly typed structure is defined with `usize` counters (non-negative integers tied to the architecture).
/// `Default` initializes all these counters to zero automatically on creation.
#[derive(Clone, Default, Debug)]
pub struct DeletionReport {
    pub duplicatas_removed: usize,
    pub previously_cleaned: usize,
    pub no_peaks_list: usize,
    pub no_smiles_no_inchi_no_inchikey: usize,
    pub no_precursor_mz: usize,
    pub low_entropy_score: usize,
    pub minimum_peaks_not_requiered: usize,
    pub all_peaks_above_precursor_mz: usize,
    pub no_peaks_in_mz_range: usize,
    pub minimum_high_peaks_not_requiered: usize,
    pub no_or_bad_adduct: usize,
    pub low_resolution_ms2: usize,
    pub ms2_chemical_crash: usize,
}
