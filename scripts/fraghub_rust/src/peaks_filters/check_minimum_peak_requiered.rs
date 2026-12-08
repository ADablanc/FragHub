// src/peaks_filters/check_minimum_peak_requiered.rs

/// Checks that a spectrum contains a minimum number of peaks.
/// 
/// For a Python developer: this function filters out spectra with too little information.
/// Unlike Python, where an exception would be raised or `None` returned, 
/// an empty vector `Vec::new()` is returned here to signal that the spectrum must be ignored,
/// and the `deletion_reason` variable is updated.
///
/// # Arguments
/// * `peaks` - Vector of `(m/z, intensity)` tuples. Comparable to a `List[Tuple[float, float]]` in Python.
/// * `n_peaks` - The minimum number of peaks required (type `usize`: positive integer used for sizes/indices in Rust).
/// * `deletion_reason` - A mutable reference (`&mut`) to an `Option<String>`. 
///   Python equivalent: passing a mutable list or dict to get back the deletion reason.
///
/// # Returns
/// * `Vec<(f64, f64)>` : The peak list (empty if the required minimum is not reached).
pub fn check_minimum_peak_requiered(
    peaks: Vec<(f64, f64)>,
    n_peaks: usize,
    deletion_reason: &mut Option<String>
) -> Vec<(f64, f64)> {
    if peaks.len() < n_peaks {
        // In Rust, the star `*` dereferences the pointer to modify the value it points to.
        // `Some(...)` is Rust's (safe) way of saying "there is a value", as opposed to `None`.
        *deletion_reason = Some("spectrum deleted because its number of peaks is below the threshold chosen by the user".to_string());
        Vec::new() // Returns an empty vector (without using the `return` keyword at the end of a block).
    } else {
        peaks // If all is well, the peak list is returned intact (ownership handed back).
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimum_number_of_peaks() {
        let peaks = vec![(50.0, 1.0), (60.0, 2.0), (70.0, 3.0)];
        let mut reason = None;
        assert_eq!(check_minimum_peak_requiered(peaks.clone(), 3, &mut reason), peaks);   // 3 peaks for 3 required: kept
        assert!(reason.is_none());
        assert!(check_minimum_peak_requiered(peaks, 4, &mut reason).is_empty());
        assert!(reason.unwrap().contains("number of peaks is below the threshold"));
    }
}
