// src/peaks_filters/keep_mz_in_range.rs

/// Removes the peaks that fall outside the m/z range [mz_from, mz_to].
///
/// # Arguments
/// * `peaks` (Vec<(f64, f64)>) : The `mut`able vector of peaks.
/// * `mz_from` (f64) : Lower bound of the m/z mass.
/// * `mz_to` (f64) : Upper bound of the m/z mass.
/// * `deletion_reason` (&mut Option<String>) : Mutable reference to track the deletion.
///
/// # Returns
/// * `Vec<(f64, f64)>` : The filtered list (empty if all peaks are removed).
pub fn keep_mz_in_range(
    mut peaks: Vec<(f64, f64)>,
    mz_from: f64,
    mz_to: f64,
    deletion_reason: &mut Option<String>
) -> Vec<(f64, f64)> {
    // As for `remove_peak_above_precursormz`, `.retain()` modifies the vector in place.
    // Elements meeting the condition `mz >= mz_from && mz <= mz_to` are kept (`true`), the rest is discarded.
    peaks.retain(|&(mz, _)| mz >= mz_from && mz <= mz_to);

    if peaks.is_empty() {
        *deletion_reason = Some("spectrum deleted because peaks list is empty after removing peaks out of mz range choiced by the user".to_string());
    }

    peaks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds_included() {
        let mut reason = None;
        let out = keep_mz_in_range(vec![(49.9, 1.0), (50.0, 2.0), (100.0, 3.0), (2000.0, 4.0), (2000.1, 5.0)], 50.0, 2000.0, &mut reason);
        assert_eq!(out, vec![(50.0, 2.0), (100.0, 3.0), (2000.0, 4.0)]);
        assert!(reason.is_none());
    }

    #[test]
    fn no_peak_left_spectrum_deleted() {
        let mut reason = None;
        assert!(keep_mz_in_range(vec![(10.0, 1.0)], 50.0, 2000.0, &mut reason).is_empty());
        assert!(reason.unwrap().contains("out of mz range"));
    }
}
