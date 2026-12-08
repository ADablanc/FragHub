// src/peaks_filters/check_minimum_of_high_peaks_requiered.rs

/// Checks that a minimum number of peaks of a given intensity is present.
/// 
/// For a Python developer: this function combines computing a max, computing a threshold, 
/// and a conditional count, while avoiding manual loops thanks to iterators.
///
/// # Arguments
/// * `peaks` (Vec<(f64, f64)>) : The spectrum's peak list.
/// * `intensity_percent` (f64) : The percentage of the maximum intensity required as threshold.
/// * `no_peaks` (usize) : The minimum number of peaks that must exceed this threshold.
/// * `deletion_reason` (&mut Option<String>) : Mutable pointer to record the reason if the spectrum is rejected.
///
/// # Returns
/// * `Vec<(f64, f64)>` : The peak list (empty if the condition is not met).
pub fn check_minimum_of_high_peaks_requiered(
    peaks: Vec<(f64, f64)>,
    intensity_percent: f64,
    no_peaks: usize,
    deletion_reason: &mut Option<String>
) -> Vec<(f64, f64)> {
    if peaks.is_empty() {
        return peaks;
    }

    // Finds the maximum intensity in the spectrum.
    let max_int = peaks.iter().map(|p| p.1).fold(0.0_f64, f64::max);
    
    // Computes the absolute threshold from the percentage passed as argument.
    let threshold = max_int * (intensity_percent / 100.0);

    // `.iter()` goes through the list.
    // `.filter()` keeps only the elements above the threshold (closure returning `true`).
    // `.count()` finally counts the filtered elements. (Very fast and without memory allocation.)
    let high_peaks_count = peaks.iter().filter(|&&(_, int)| int >= threshold).count();

    if high_peaks_count < no_peaks {
        *deletion_reason = Some("spectrum deleted because peaks list does not contain minimum number of high peaks required according to the value choiced by the user".to_string());
        Vec::new() // Spectrum discarded, an empty vector is returned.
    } else {
        peaks // Valid spectrum, returned as is.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enough_high_peaks_spectrum_kept() {
        // threshold 10 % of 200 = 20: 3 peaks reach the threshold (the peak at 20 counts)
        let peaks = vec![(50.0, 200.0), (60.0, 20.0), (70.0, 19.9), (80.0, 100.0)];
        let mut reason = None;
        assert_eq!(check_minimum_of_high_peaks_requiered(peaks.clone(), 10.0, 3, &mut reason), peaks);
        assert!(reason.is_none());
    }

    #[test]
    fn not_enough_high_peaks_spectrum_deleted() {
        let mut reason = None;
        let out = check_minimum_of_high_peaks_requiered(vec![(50.0, 200.0), (60.0, 5.0)], 10.0, 2, &mut reason);
        assert!(out.is_empty());
        assert!(reason.unwrap().contains("minimum number of high peaks"));
    }

    #[test]
    fn empty_list_unchanged_without_reason() {
        let mut reason = None;
        assert!(check_minimum_of_high_peaks_requiered(Vec::new(), 10.0, 2, &mut reason).is_empty());
        assert!(reason.is_none());
    }
}
