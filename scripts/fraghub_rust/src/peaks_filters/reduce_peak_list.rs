// src/peaks_filters/reduce_peak_list.rs

/// Reduces the peak list to keep only the `max_peaks` most intense peaks.
/// 
/// For a Python developer: this function amounts to sorting a list by intensity 
/// in descending order, slicing the list at `max_peaks`, then re-sorting it by ascending m/z.
///
/// # Arguments
/// * `peaks` (Vec<(f64, f64)>) : The `mut`able vector of peaks.
/// * `max_peaks` (usize) : The maximum number of peaks to keep.
///
/// # Returns
/// * `Vec<(f64, f64)>` : The reduced peak list.
pub fn reduce_peak_list(
    mut peaks: Vec<(f64, f64)>,
    max_peaks: usize
) -> Vec<(f64, f64)> {
    if peaks.len() > max_peaks {
        // In Rust, floats (`f64`) cannot be compared directly with `.cmp()` 
        // because of the special value `NaN` (Not a Number). `partial_cmp` is used, which returns an `Option`.
        // `unwrap_or(std::cmp::Ordering::Equal)` handles the case where `NaN` appears by treating them as equal.
        // Descending sort on intensity (`b.1` vs `a.1`).
        peaks.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        
        // `.truncate()` cuts the vector in place to keep only the first N elements. 
        // It is the equivalent of `peaks = peaks[:max_peaks]` in Python, but without copying memory.
        peaks.truncate(max_peaks);
        
        // Ascending sort on m/z (`a.0` vs `b.0`).
        peaks.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    }
    peaks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_most_intense_sorted_by_mz() {
        let peaks = vec![(300.0, 5.0), (100.0, 50.0), (200.0, 1.0), (150.0, 30.0)];
        assert_eq!(reduce_peak_list(peaks, 2), vec![(100.0, 50.0), (150.0, 30.0)]);
    }

    #[test]
    fn short_enough_list_unchanged_in_its_order() {
        let peaks = vec![(300.0, 5.0), (100.0, 50.0)];
        assert_eq!(reduce_peak_list(peaks.clone(), 2), peaks);
    }
}
