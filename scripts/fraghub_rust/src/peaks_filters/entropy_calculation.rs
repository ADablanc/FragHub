// src/peaks_filters/entropy_calculation.rs

/// Computes the "normalized entropy" of a spectrum (Li et al. 2021, Nature Methods -
/// convention used by MoNA/MassBank), bounded between 0 and 1.
///
/// For a Python developer: this is the exact equivalent of your function optimised with `@jit(nopython=True)` via Numba.
/// In Rust, a `&[f64]` is passed (a *slice*, a read-only view of part of an array).
/// It is lighter than passing a `Vec` because it does not require owning the memory.
///
/// # Formula
/// * `p_i = I_i / sum(I_j)`               : intensity normalization.
/// * `S = - sum(p_i * ln(p_i))`           : spectral entropy (in nats, NATURAL logarithm).
/// * `S_norm = S / ln(N)`                 : normalized entropy (N = number of peaks), bounded [0, 1].
///
/// ⚠️ Before the fix, this function used `log2` (bits, base 2) instead of `ln`
/// (nats, base e) and never divided by `ln(N)`: it therefore returned the raw
/// entropy (unbounded, growing with the number of peaks) instead of the "normalized
/// entropy" [0, 1] expected by the interface threshold (`remove_spectrum_under_entropy_score_value`,
/// whose default value is 0.5 — consistent only with a 0-1 scale).
///
/// # Arguments
/// * `peak_intensities` (&[f64]) : Array containing only the peak intensities.
///
/// # Returns
/// * `f64` : The normalized entropy (0.0 to 1.0).
pub fn entropy_calculation(peak_intensities: &[f64]) -> f64 {
    // Only strictly positive intensities are kept (a peak at 0 takes part
    // neither in the total sum, nor in the count N, nor in the entropy).
    let total_intensity: f64 = peak_intensities.iter().filter(|&&i| i > 0.0).sum();

    if total_intensity <= 0.0 {
        return 0.0;
    }

    // In Rust, any variable that will be modified must be explicitly declared `mut`.
    let mut entropy = 0.0;
    let mut n_peaks: usize = 0;

    // Iteration over the slice. `&intensity` gets the f64 value without dereferencing manually.
    for &intensity in peak_intensities {
        if intensity > 0.0 {
            let prob = intensity / total_intensity;
            // Strict equivalent of `-np.sum(probabilities * np.log(probabilities))` (natural logarithm).
            entropy -= prob * prob.ln();
            n_peaks += 1;
        }
    }

    // Cannot normalize with 0 or 1 single peak (ln(1) = 0, ln(0) undefined):
    // 0.0 is returned, as the reference implementation does.
    if n_peaks <= 1 {
        return 0.0;
    }

    entropy / (n_peaks as f64).ln() // normalized entropy, bounded [0, 1]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool { (a - b).abs() < 1e-12 }

    #[test]
    fn peaks_of_equal_intensity_normalized_entropy_1() {
        assert!(close(entropy_calculation(&[5.0, 5.0]), 1.0));
        assert!(close(entropy_calculation(&[1.0, 1.0, 1.0, 1.0]), 1.0));
    }

    #[test]
    fn reference_value() {
        // p = (1/3, 2/3): S = -(1/3 ln 1/3 + 2/3 ln 2/3) = 0.636514..., divided by ln 2
        let s = -(1.0_f64 / 3.0 * (1.0_f64 / 3.0).ln() + 2.0 / 3.0 * (2.0_f64 / 3.0).ln());
        assert!(close(entropy_calculation(&[1.0, 2.0]), s / 2.0_f64.ln()));
        assert!((entropy_calculation(&[1.0, 2.0]) - 0.918296).abs() < 1e-6);
    }

    #[test]
    fn one_peak_or_none_gives_0_and_zero_peaks_ignored() {
        assert_eq!(entropy_calculation(&[]), 0.0);
        assert_eq!(entropy_calculation(&[10.0]), 0.0);
        assert_eq!(entropy_calculation(&[0.0, -1.0]), 0.0);
        assert!(close(entropy_calculation(&[5.0, 0.0, 5.0]), 1.0));   // the zero peak does not count in N
    }

    #[test]
    fn always_between_0_and_1() {
        let e = entropy_calculation(&[1000.0, 1.0, 1.0, 1.0]);
        assert!(e > 0.0 && e < 0.2);
    }
}
