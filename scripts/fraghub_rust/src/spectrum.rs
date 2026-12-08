use std::collections::HashMap;

/// Central data structure representing a mass spectrum.
///
/// For a Python developer: it is the equivalent of a `dataclass` or a typed dictionary.
/// The `#[derive(...)]` attribute asks the Rust compiler to generate 
/// automatically the code to copy (`.clone()`), display (`print!()` / `Debug`), 
/// and create an empty spectrum (`Spectrum::default()`). Extremely handy!
#[derive(Clone, Debug, Default)]
pub struct Spectrum {
    pub metadata: HashMap<String, String>,
    pub peaks: Vec<(f64, f64)>, // Always tuples to avoid RAM fragmentation
}

/// Peak text as it used to be kept in `metadata["PEAKS_LIST"]` after cleaning
/// (`"{:.8} {:.8}"` per peak, separated by line breaks). It is no longer kept in memory (the peaks were
/// stored twice): it is built only where it is written (DELETED_SPECTRUMS files of the steps that
/// follow cleaning) or counted (choice of the duplicate kept).
/// Number of decimals of the values COMPUTED by FragHub (recomputed m/z, masses, converted retention time,
/// intensities scaled to 1), like the entropy. A value read from a file is never rounded.
pub const COMPUTED_DECIMALS: f64 = 1e8;

/// Computed value rounded to 8 decimals. Previously, the result of a division or a sum was written with all
/// its digits ("0.16666666666666666", "195.08765155999998", "893.6960000000009").
/// A value too large to be rounded this way, or non-finite, is returned as is.
pub fn round_computed(x: f64) -> f64 {
    if !x.is_finite() || x.abs() >= 1e7 {
        return x;
    }
    (x * COMPUTED_DECIMALS).round() / COMPUTED_DECIMALS
}

/// Text of a computed value: at most 8 decimals, without useless zeros ("195.08765156", "1.5", "2").
pub fn computed_text(x: f64) -> String {
    round_computed(x).to_string()
}

pub fn peaks_text(peaks: &[(f64, f64)]) -> String {
    let mut text = String::with_capacity(peaks.len() * 24);
    for (i, &(mz, int)) in peaks.iter().enumerate() {
        if i > 0 { text.push('\n'); }
        text.push_str(&format!("{:.8} {:.8}", mz, int));
    }
    text
}

/// `PEAKS_LIST` text of a spectrum: the one in the metadata if present (de novo formulas), otherwise the one from the peaks.
pub fn peaks_list_text(spec: &Spectrum) -> String {
    match spec.metadata.get("PEAKS_LIST") {
        Some(text) => text.clone(),
        None => peaks_text(&spec.peaks),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peaks_text_eight_decimals() {
        assert_eq!(peaks_text(&[(100.5, 1.0), (200.123456789, 0.5)]), "100.50000000 1.00000000\n200.12345679 0.50000000");
        assert_eq!(peaks_text(&[]), "");
    }

    #[test]
    fn computed_values_at_most_eight_decimals() {
        assert_eq!(computed_text(1.0 / 6.0), "0.16666667");
        assert_eq!(computed_text(194.08037556 + 1.007276), "195.08765156");      // was 195.08765155999998
        assert_eq!(computed_text(893.6960000000009), "893.696");
        assert_eq!(computed_text(70.99 / 60.0), "1.18316667");
        // Already short values: unchanged, no zeros added
        assert_eq!(computed_text(0.2), "0.2");
        assert_eq!(computed_text(1.5), "1.5");
        assert_eq!(computed_text(2.0), "2");
        assert_eq!(computed_text(-1.007276), "-1.007276");
        assert_eq!(computed_text(1234.56789012), "1234.56789012");
        // Non-finite or very large: returned as is
        assert!(round_computed(f64::NAN).is_nan());
        assert_eq!(round_computed(1.23456789012e9), 1.23456789012e9);
    }

    #[test]
    fn metadata_text_takes_priority() {
        let mut s = Spectrum { peaks: vec![(100.0, 1.0)], ..Default::default() };
        assert_eq!(peaks_list_text(&s), "100.00000000 1.00000000");
        s.metadata.insert("PEAKS_LIST".into(), "100 1 C5H5N5+/0.1".into());
        assert_eq!(peaks_list_text(&s), "100 1 C5H5N5+/0.1");
    }
}
