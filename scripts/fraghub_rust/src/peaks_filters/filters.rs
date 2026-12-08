// src/peaks_filters/filters.rs
use std::collections::HashMap;

/// Mandatory filter: removes unusable peaks, i.e. those
/// - with a negative, zero, NaN or infinite intensity,
/// - with a negative, zero, NaN or infinite m/z.
///
/// A NaN m/z or intensity breaks sorting (and since Rust 1.81 a sort whose comparison
/// is not consistent can crash the program); an infinite intensity makes
/// normalization wrong (inf / inf = NaN). On clean data, nothing is removed.
///
/// For a Python developer: in Rust, passing `mut peaks: Vec` transfers "ownership"
/// of the variable to this function. The function may modify it and must return it.
///
/// # Arguments
/// * `peaks` (Vec<(f64, f64)>) : The list of `(m/z, intensity)` tuples to filter.
///
/// # Returns
/// * `Vec<(f64, f64)>` : The cleaned peak list.
pub fn remove_non_positive_peaks(mut peaks: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    peaks.retain(|&(mz, int)| mz.is_finite() && mz > 0.0 && int.is_finite() && int > 0.0);
    peaks
}

/// Main entry point to filter a spectrum according to the user's preferences.
///
/// For a Python developer: a `parameters` dictionary is received.
/// The type `&HashMap<String, f64>` means a "read-only" borrow (borrowing).
/// This dictionary cannot be modified, but it can be read freely.
///
/// Using `Option<f64>` for `precursormz` is the Rust counterpart of `Optional[float]` 
/// (can be a float or None).
///
/// # Arguments
/// * `peaks` (Vec<(f64, f64)>) : The peak list of the spectrum to process.
/// * `precursormz` (Option<f64>) : The precursor m/z mass (optional).
/// * `charge` (u32) : Absolute value of the precursor charge, read from the adduct (1 if unknown).
/// * `parameters` (&HashMap<String, f64>) : The dictionary of user-defined parameters.
/// * `deletion_reason` (&mut Option<String>) : Mutable pointer to record the reason if the spectrum is rejected.
///
/// # Returns
/// * `Vec<(f64, f64)>` : The new peak list after all filters (may be empty if the spectrum is rejected).
pub fn apply_filters(
    mut peaks: Vec<(f64, f64)>,
    precursormz: Option<f64>,
    charge: u32,
    parameters: &HashMap<String, f64>,
    deletion_reason: &mut Option<String>
) -> Vec<(f64, f64)> {

    // Filter order:
    //   1. those that REMOVE peaks (m/z > precursor, outside the m/z range, reduction to the top N),
    //   2. then those that CHECK the final spectrum (minimum number of peaks, high peaks),
    //   3. intensity normalization last among the transformations,
    // so that the thresholds and the maximum (= 1) apply to the spectrum actually written.

    // --- Step 1: Mandatory filter ---
    peaks = remove_non_positive_peaks(peaks);
    // No usable peak left: generic reason "peaks list is empty" (otherwise the next filter
    // would record a wrong reason, for example "peaks above the precursor").
    if peaks.is_empty() { return peaks; }

    // --- Filter 1: Remove peaks above precursor m/z ---
    if parameters.get("remove_peak_above_precursormz").copied().unwrap_or(0.0) == 1.0 {
        // `if let Some(pmz) = precursormz` checks that precursormz is not None,
        // and unpacks its value into `pmz` if it exists. (Pattern matching)
        if let Some(pmz) = precursormz {
            peaks = super::remove_peak_above_precursormz::remove_peak_above_precursormz(peaks, pmz, charge, deletion_reason);
            if peaks.is_empty() { return peaks; }
        }
    }

    // --- Filter 2: Keep peaks within a user-defined m/z range ---
    if parameters.get("keep_mz_in_range").copied().unwrap_or(0.0) == 1.0 {
        let mz_from = parameters.get("keep_mz_in_range_from_mz").copied().unwrap_or(0.0);
        let mz_to = parameters.get("keep_mz_in_range_to_mz").copied().unwrap_or(0.0);
        peaks = super::keep_mz_in_range::keep_mz_in_range(peaks, mz_from, mz_to, deletion_reason);
        if peaks.is_empty() { return peaks; }
    }

    // --- Filter 3: Reduce peak list to a maximum number of peaks ---
    if parameters.get("reduce_peak_list").copied().unwrap_or(0.0) == 1.0 {
        let max_peaks = parameters.get("reduce_peak_list_max_peaks").copied().unwrap_or(0.0) as usize;
        peaks = super::reduce_peak_list::reduce_peak_list(peaks, max_peaks);
    }

    // --- Filter 4: Check minimum required peak count (on the final list) ---
    // In Rust, to read a value from a HashMap, `.get()` is used. It returns an `Option<&f64>`.
    // `.copied()` turns the `Option<&f64>` into an `Option<f64>`.
    // `.unwrap_or(0.0)` extracts the value, or returns `0.0` if the key does not exist. (Replaces Python's `.get(key, 0.0)`.)
    if parameters.get("check_minimum_peak_requiered").copied().unwrap_or(0.0) == 1.0 {
        // `as usize` casts `f64` to `usize` (positive integer).
        let n_peaks = parameters.get("check_minimum_peak_requiered_n_peaks").copied().unwrap_or(0.0) as usize;
        peaks = super::check_minimum_peak_requiered::check_minimum_peak_requiered(peaks, n_peaks, deletion_reason);
        if peaks.is_empty() { return peaks; }
    }

    // --- Filter 5: Normalize peak intensity (after any peak removal, so the max is 1) ---
    if parameters.get("normalize_intensity").copied().unwrap_or(0.0) == 1.0 {
        peaks = super::normalize_intensity::normalize_intensity(peaks);
        if peaks.is_empty() { return peaks; }
    }

    // --- Filter 6: Check minimum number of high-intensity peaks ---
    if parameters.get("check_minimum_of_high_peaks_requiered").copied().unwrap_or(0.0) == 1.0 {
        let intensity_percent = parameters.get("check_minimum_of_high_peaks_requiered_intensity_percent").copied().unwrap_or(0.0);
        let no_peaks = parameters.get("check_minimum_of_high_peaks_requiered_no_peaks").copied().unwrap_or(0.0) as usize;
        peaks = super::check_minimum_of_high_peaks_requiered::check_minimum_of_high_peaks_requiered(peaks, intensity_percent, no_peaks, deletion_reason);
        if peaks.is_empty() { return peaks; }
    }

    peaks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(pairs: &[(&str, f64)]) -> HashMap<String, f64> {
        pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
    }

    #[test]
    fn min_peak_count_is_checked_after_peak_removal() {
        // 4 peaks, 2 of them above the precursor (100 + 5 Da): 2 remain < 3 required -> spectrum rejected.
        let peaks = vec![(50.0, 10.0), (80.0, 20.0), (150.0, 30.0), (200.0, 40.0)];
        let p = params(&[
            ("check_minimum_peak_requiered", 1.0), ("check_minimum_peak_requiered_n_peaks", 3.0),
            ("remove_peak_above_precursormz", 1.0),
        ]);
        let mut reason = None;
        let out = apply_filters(peaks, Some(100.0), 1, &p, &mut reason);
        assert!(out.is_empty());
        assert!(reason.unwrap().contains("number of peaks is below"));
    }

    #[test]
    fn min_peak_count_is_checked_after_mz_range() {
        let peaks = vec![(30.0, 10.0), (40.0, 20.0), (60.0, 30.0), (70.0, 40.0)];
        let p = params(&[
            ("check_minimum_peak_requiered", 1.0), ("check_minimum_peak_requiered_n_peaks", 3.0),
            ("keep_mz_in_range", 1.0), ("keep_mz_in_range_from_mz", 50.0), ("keep_mz_in_range_to_mz", 2000.0),
        ]);
        let mut reason = None;
        assert!(apply_filters(peaks, None, 1, &p, &mut reason).is_empty());
    }

    #[test]
    fn max_intensity_is_one_after_all_filters() {
        // The most intense peak (m/z 300) is out of range: after filtering, the maximum must still be 1.
        let peaks = vec![(60.0, 10.0), (70.0, 40.0), (300.0, 100.0)];
        let p = params(&[
            ("normalize_intensity", 1.0),
            ("keep_mz_in_range", 1.0), ("keep_mz_in_range_from_mz", 50.0), ("keep_mz_in_range_to_mz", 200.0),
        ]);
        let mut reason = None;
        let out = apply_filters(peaks, None, 1, &p, &mut reason);
        assert_eq!(out, vec![(60.0, 0.25), (70.0, 1.0)]);
    }

    #[test]
    fn unusable_peaks_removed() {
        let peaks = vec![
            (f64::NAN, 10.0), (f64::INFINITY, 10.0), (-5.0, 10.0), (0.0, 10.0),
            (60.0, f64::NAN), (70.0, f64::INFINITY), (80.0, 0.0), (90.0, -1.0),
            (100.0, 20.0), (110.0, 40.0),
        ];
        assert_eq!(remove_non_positive_peaks(peaks), vec![(100.0, 20.0), (110.0, 40.0)]);
    }

    #[test]
    fn clean_spectrum_unchanged_by_mandatory_filter() {
        let peaks = vec![(50.5, 1.0), (60.25, 1e-9), (1999.9, 1e9)];
        assert_eq!(remove_non_positive_peaks(peaks.clone()), peaks);
    }

    #[test]
    fn no_usable_peak_generic_reason() {
        // All intensities zero: the reason must not be the one of the "precursor" filter.
        let peaks = vec![(50.0, 0.0), (300.0, 0.0)];
        let p = params(&[("remove_peak_above_precursormz", 1.0)]);
        let mut reason = None;
        assert!(apply_filters(peaks, Some(100.0), 1, &p, &mut reason).is_empty());
        assert!(reason.is_none());
    }

    #[test]
    fn multiply_charged_fragments_kept_in_pipeline() {
        // [M+2H]2+ at m/z 300: the fragments at 450 and 550 are kept (limit 605), 700 is removed.
        let peaks = vec![(100.0, 10.0), (450.0, 50.0), (550.0, 100.0), (700.0, 5.0)];
        let p = params(&[("remove_peak_above_precursormz", 1.0)]);
        let mut reason = None;
        assert_eq!(apply_filters(peaks.clone(), Some(300.0), 2, &p, &mut reason).len(), 3);
        assert_eq!(apply_filters(peaks, Some(300.0), 1, &p, &mut reason).len(), 1);
    }

    #[test]
    fn valid_spectrum_passes_all_filters() {
        let peaks = vec![(55.0, 5.0), (60.0, 50.0), (75.0, 100.0), (90.0, 80.0)];
        let p = params(&[
            ("normalize_intensity", 1.0), ("remove_peak_above_precursormz", 1.0),
            ("check_minimum_peak_requiered", 1.0), ("check_minimum_peak_requiered_n_peaks", 3.0),
            ("reduce_peak_list", 1.0), ("reduce_peak_list_max_peaks", 500.0),
            ("keep_mz_in_range", 1.0), ("keep_mz_in_range_from_mz", 50.0), ("keep_mz_in_range_to_mz", 2000.0),
            ("check_minimum_of_high_peaks_requiered", 1.0),
            ("check_minimum_of_high_peaks_requiered_intensity_percent", 5.0),
            ("check_minimum_of_high_peaks_requiered_no_peaks", 2.0),
        ]);
        let mut reason = None;
        let out = apply_filters(peaks, Some(120.0), 1, &p, &mut reason);
        assert_eq!(out.len(), 4);
        assert!(reason.is_none());
        assert_eq!(out.iter().map(|p| p.1).fold(0.0_f64, f64::max), 1.0);
    }
}
