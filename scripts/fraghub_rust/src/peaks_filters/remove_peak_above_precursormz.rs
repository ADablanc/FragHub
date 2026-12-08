// src/peaks_filters/remove_peak_above_precursormz.rs

/// Removes the peaks whose m/z value is greater than the precursor mass (+ 5 Da).
///
/// Multiply charged precursor (e.g. `[M+2H]2+`): a fragment that keeps a single charge can have an m/z
/// much larger than the precursor's (up to about charge x precursor m/z). The limit
/// is therefore `charge x precursor m/z + 5 Da`. For a charge of 1, the limit is unchanged.
/// 
/// For a Python developer: the `.retain()` method is used.
/// It is the highly optimised equivalent of a list comprehension `[p for p in peaks if p[0] < limit]`.
/// In Rust, `.retain()` modifies the vector in place without allocating new memory.
///
/// # Arguments
/// * `peaks` - The `mut`able vector of peaks (the function takes ownership of the list and may modify it).
/// * `precursormz` - The precursor m/z mass (type `f64`, a 64-bit float).
/// * `charge` - Absolute value of the precursor charge, read from the adduct (1 if unknown).
/// * `deletion_reason` - Mutable reference used to write the reason if everything is removed.
///
/// # Returns
/// * `Vec<(f64, f64)>` : The peak list without those above the threshold.
pub fn remove_peak_above_precursormz(
    mut peaks: Vec<(f64, f64)>,
    precursormz: f64,
    charge: u32,
    deletion_reason: &mut Option<String>
) -> Vec<(f64, f64)> {
    // In Rust, typing is strict: write 5.0 (float) and not 5 (integer).
    // For a charge of 1, `precursormz * 1.0` is exactly `precursormz`: same limit as before.
    let limit = precursormz * (charge.max(1) as f64) + 5.0;
    
    // `.retain()` keeps only the elements for which the closure (anonymous function) returns `true`.
    // The `&` in `|&(mz, _)|` destructures the reference to the tuple without consuming it.
    // The underscore `_` ignores the second value (intensity), which is not needed here.
    peaks.retain(|&(mz, _)| mz < limit);

    if peaks.is_empty() {
        *deletion_reason = Some("spectrum deleted because peaks list is empty after removing peaks above precursor m/z".to_string());
    }

    peaks // Returns the filtered list.
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn charge_one_limit_unchanged() {
        let mut reason = None;
        let out = remove_peak_above_precursormz(vec![(100.0, 1.0), (104.9, 1.0), (105.0, 1.0)], 100.0, 1, &mut reason);
        assert_eq!(out, vec![(100.0, 1.0), (104.9, 1.0)]);
    }

    #[test]
    fn multiply_charged_keeps_fragments_above_precursor() {
        // [M+2H]2+ at m/z 500: a singly charged fragment at m/z 800 is real, kept; 1006 is beyond 2 x 500 + 5.
        let mut reason = None;
        let out = remove_peak_above_precursormz(vec![(200.0, 1.0), (800.0, 1.0), (1004.0, 1.0), (1006.0, 1.0)], 500.0, 2, &mut reason);
        assert_eq!(out, vec![(200.0, 1.0), (800.0, 1.0), (1004.0, 1.0)]);
        // Charge 3: limit 3 x 400 + 5 = 1205.
        let out = remove_peak_above_precursormz(vec![(900.0, 1.0), (1204.0, 1.0), (1210.0, 1.0)], 400.0, 3, &mut reason);
        assert_eq!(out, vec![(900.0, 1.0), (1204.0, 1.0)]);
    }

    #[test]
    fn charge_zero_treated_as_one() {
        let mut reason = None;
        let out = remove_peak_above_precursormz(vec![(100.0, 1.0), (300.0, 1.0)], 100.0, 0, &mut reason);
        assert_eq!(out, vec![(100.0, 1.0)]);
    }
}
