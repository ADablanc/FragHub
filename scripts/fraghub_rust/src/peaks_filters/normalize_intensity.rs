// src/peaks_filters/normalize_intensity.rs

/// Normalizes peak intensities so that the most intense peak has a value of 1.0.
/// 
/// For a Python developer: in Python one would write `max_int = max([p[1] for p in peaks])`.
/// In Rust, a powerful functional concept is used: iterators.
///
/// # Arguments
/// * `peaks` (Vec<(f64, f64)>) : The `mut`able vector of peaks.
///
/// # Returns
/// * `Vec<(f64, f64)>` : The list of normalized peaks.
pub fn normalize_intensity(mut peaks: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    if peaks.is_empty() {
        return peaks; // Early exit with `return`.
    }

    // 1. `.iter()`: creates an iterator over the elements (without consuming them).
    // 2. `.map(|p| p.1)`: extracts only the second value (the intensity).
    // 3. `.fold(0.0_f64, f64::max)`: equivalent of `reduce` in Python. 
    //    Starts from 0.0 and at each step keeps the maximum of the accumulator and the current value.
    let max_int = peaks.iter().map(|p| p.1).fold(0.0_f64, f64::max);

    if max_int != 0.0 {
        // Iterate with `&mut` (mutable reference) to modify each peak in place.
        for p in &mut peaks {
            // Relative intensity rounded to 8 decimals ("0.16666667" and not "0.16666666666666666"): the value
            // kept in memory is the one written, so the entropy and the SPLASH are those of the written spectrum.
            // A very weak peak is never rounded to zero (it then keeps its exact value).
            let relative = p.1 / max_int;
            let rounded = crate::spectrum::round_computed(relative);
            p.1 = if rounded > 0.0 { rounded } else { relative };
        }
        peaks
    } else {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn most_intense_peak_is_1() {
        assert_eq!(normalize_intensity(vec![(50.0, 50.0), (60.0, 200.0), (70.0, 100.0)]),
                   vec![(50.0, 0.25), (60.0, 1.0), (70.0, 0.5)]);
    }

    #[test]
    fn intensities_rounded_to_eight_decimals() {
        let out = normalize_intensity(vec![(50.0, 10.0), (60.0, 60.0), (70.0, 24.7102), (80.0, 100.0)]);
        // 10/60 = 0.1666…; 24.7102/100 gave 0.24710200000000002
        let int: Vec<String> = out.iter().map(|p| p.1.to_string()).collect();
        assert_eq!(int, ["0.1", "0.6", "0.247102", "1"]);
        assert_eq!(normalize_intensity(vec![(50.0, 1.0), (60.0, 6.0)])[0].1.to_string(), "0.16666667");
        // Peak a billion times weaker than the most intense one: not rounded to zero
        let tiny = normalize_intensity(vec![(50.0, 1.0), (60.0, 1e9)]);
        assert_eq!(tiny[0].1, 1e-9);
    }

    #[test]
    fn intensities_all_zero_or_empty_list() {
        assert!(normalize_intensity(vec![(50.0, 0.0), (60.0, 0.0)]).is_empty());
        assert!(normalize_intensity(Vec::new()).is_empty());
    }
}
