// src/splash_generator.rs
use pyo3::prelude::*;
use rayon::prelude::*;
use sha2::{Digest, Sha256};
use std::cmp::Ordering;

const EPS_CORRECTION: f64 = 1.0e-7;
const MZ_PRECISION_FACTOR: f64 = 1_000_000.0;
const INTENSITY_PRECISION_FACTOR: f64 = 1.0;
const INTENSITY_MAP: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";

#[derive(Clone)]
struct SplashSpectrum {
    peaks: Vec<(f64, f64)>, // mz, intensity
}

impl SplashSpectrum {
    fn new(mut raw_peaks: Vec<(f64, f64)>) -> Self {
        let max_int = raw_peaks.iter().map(|&(_, i)| i).fold(0.0_f64, f64::max);
        if max_int > 0.0 {
            for (_, int) in &mut raw_peaks {
                *int = (*int / max_int) * 100.0;
            }
        }
        Self { peaks: raw_peaks }
    }

    fn filter(&self, top_ions: Option<usize>, base_peak_percentage: Option<f64>) -> Self {
        let mut filtered = self.peaks.clone();
        if let Some(pct) = base_peak_percentage {
            let base_int = filtered.iter().map(|&(_, i)| i).fold(0.0_f64, f64::max);
            filtered.retain(|&(_, i)| i + EPS_CORRECTION >= pct * base_int);
        }
        if let Some(top) = top_ions {
            filtered.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(Ordering::Equal).then(a.0.partial_cmp(&b.0).unwrap_or(Ordering::Equal)));
            filtered.truncate(top);
        }
        Self { peaks: filtered }
    }
}

/// Computes the SPLASH (unique fingerprint) of a mass spectrum.
///
/// For a Python developer: this function performs a fairly complex hashing of the peaks.
/// In Python, heavy string manipulation and repeated sorts (`sort()`) on every spectrum
/// would end up blocking the processor. Here, everything runs at a very low level (directly on
/// bytes via the `sha2` crate) with a highly optimised sort, which makes it blazingly fast.
fn calculate_splash(spectrum: &SplashSpectrum) -> Option<String> {
    if spectrum.peaks.is_empty() { return None; }
    let initial_block = "splash10";

    let calc_hist = |spec: &SplashSpectrum, base: f64, length: usize, bin_size: f64| -> String {
        let mut hist = vec![0.0; length];
        for &(mz, int) in &spec.peaks {
            let idx = (mz / bin_size) as usize % length;
            hist[idx] += int;
        }
        let max_hist = hist.iter().cloned().fold(0.0_f64, f64::max);
        let mut out = String::with_capacity(length);
        for x in hist {
            let val = (EPS_CORRECTION + (base - 1.0) * x / max_hist) as usize;
            out.push(INTENSITY_MAP[val.min(INTENSITY_MAP.len() - 1)] as char);
        }
        out
    };

    let filtered_spec = spectrum.filter(Some(10), Some(0.1));
    let hist_str = calc_hist(&filtered_spec, 3.0, 10, 5.0);

    let mut n = i64::from_str_radix(&hist_str, 3).unwrap_or(0);
    let mut digits = Vec::new();
    if n == 0 { digits.push(0); }
    while n > 0 {
        digits.push((n % 36) as usize);
        n /= 36;
    }
    let mut prefilter_block = String::new();
    for &d in digits.iter().rev() {
        prefilter_block.push(INTENSITY_MAP[d] as char);
    }
    let prefilter_block = format!("{:0>4}", prefilter_block);
    let similarity_block = calc_hist(spectrum, 10.0, 10, 100.0);

    let mut formatted_peaks: Vec<(i64, i64)> = spectrum.peaks.iter().map(|&(mz, int)| {
        (((mz + EPS_CORRECTION) * MZ_PRECISION_FACTOR) as i64, ((int + EPS_CORRECTION) * INTENSITY_PRECISION_FACTOR) as i64)
    }).collect();

    formatted_peaks.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    let mut spectrum_str = String::new();
    for (i, &(mz, int)) in formatted_peaks.iter().enumerate() {
        if i > 0 { spectrum_str.push(' '); }
        spectrum_str.push_str(&format!("{}:{}", mz, int));
    }

    let mut hasher = Sha256::new();
    hasher.update(spectrum_str.as_bytes());
    let hash_result = hex::encode(hasher.finalize());
    let exact_hash = &hash_result[..20];
    Some(format!("{}-{}-{}-{}", initial_block, prefilter_block, similarity_block, exact_hash))
}

/// Removes unusable peaks (zero, negative or non-numeric intensity or m/z) then computes the SPLASH.
///
/// These peaks used to be removed later (mandatory cleaning filter), therefore AFTER the SPLASH: the same spectrum
/// had two SPLASH depending on whether it was exported with or without its zero-intensity peaks (GNPS: the JSON keeps them,
/// the MSP and the MGF do not), and deduplication (SPLASH + InChIKey) did not recognise the duplicate. A peak
/// with intensity 0 adds nothing: the kept spectrum does not change, only its SPLASH becomes the same everywhere.
fn clean_peaks_and_splash(spec: &mut crate::spectrum::Spectrum) -> Option<String> {
    let peaks = std::mem::take(&mut spec.peaks);
    spec.peaks = crate::peaks_filters::filters::remove_non_positive_peaks(peaks);
    calculate_splash(&SplashSpectrum::new(spec.peaks.clone()))
}

/// SPLASH of an already cleaned peak list (None if it is empty). Used when cleaning spectra: the SPLASH
/// written to the outputs is the one of the written peaks (spectrum_cleaning.rs).
pub(crate) fn splash_of_peaks(peaks: &[(f64, f64)]) -> Option<String> {
    calculate_splash(&SplashSpectrum::new(peaks.to_vec()))
}

/// Entry point for the parallel generation of SPLASH identifiers.
///
/// For a Python developer: note Rayon's `par_iter()`, which smartly splits 
/// the `chunks` of spectra between the CPU cores. The function also handles "callbacks" 
/// to Python/Vue.js to animate the graphical progress bar without blocking the interface.
pub fn generate_splash_processing(
    py: Python,
    mut spectrum_list: Vec<crate::spectrum::Spectrum>,
    filename: String,
    progress_callback: Option<PyObject>,
    total_items_callback: Option<PyObject>,
    prefix_callback: Option<PyObject>,
    item_type_callback: Option<PyObject>,
) -> PyResult<Vec<crate::spectrum::Spectrum>> {

    let total = spectrum_list.len();

    // ⚠️ ORDER IS CRITICAL FOR THE VUE.JS INTERFACE
    if let Some(cb) = &total_items_callback { cb.call1(py, (total,))?; }
    if let Some(cb) = &prefix_callback { cb.call1(py, (format!("Generating SPLASH IDs for [{}]:", filename),))?; }
    if let Some(cb) = &item_type_callback { cb.call1(py, ("spectra",))?; }

    let chunk_size = 2000;
    let mut processed = 0;

    for chunk in spectrum_list.chunks_mut(chunk_size) {
        crate::stop::check()?; // stop requested (stop.rs)
        let splash_results: Vec<Option<String>> = chunk
            .par_iter_mut()
            .map(clean_peaks_and_splash)
            .collect();

        for (spec, splash_opt) in chunk.iter_mut().zip(splash_results.into_iter()) {
            if let Some(splash_str) = splash_opt {
                spec.metadata.insert("SPLASH".to_string(), splash_str);
            }
        }

        processed += chunk.len();
        if let Some(cb) = &progress_callback { cb.call1(py, (processed,))?; }
    }

    // ⚠️ GUARANTEES 100% SO THE INTERFACE CLOSES CLEANLY
    if let Some(cb) = &progress_callback { cb.call1(py, (total,))?; }

    Ok(spectrum_list)
}


#[cfg(test)]
mod tests_unusable_peaks {
    use super::*;
    use crate::spectrum::Spectrum;

    fn spec(peaks: &[(f64, f64)]) -> Spectrum {
        let mut s = Spectrum::default();
        s.peaks = peaks.to_vec();
        s
    }

    #[test]
    fn same_splash_with_or_without_zero_intensity_peaks() {
        // GNPS CCMSLIB00000001747: the JSON has a peak at 0 that the MSP does not have
        let msp = [(100.1, 50.0), (150.2, 100.0), (200.3, 20.0)];
        let json = [(100.1, 50.0), (123.488281, 0.0), (150.2, 100.0), (200.3, 20.0)];
        let mut a = spec(&msp);
        let mut b = spec(&json);
        let sa = clean_peaks_and_splash(&mut a);
        let sb = clean_peaks_and_splash(&mut b);
        assert!(sa.is_some());
        assert_eq!(sa, sb);
        assert_eq!(b.peaks, msp.to_vec());
        // Spectrum without a usable peak: no SPLASH, empty peaks (deleted later, reason "peaks list is empty")
        let mut c = spec(&[(100.0, 0.0), (f64::NAN, 5.0)]);
        assert_eq!(clean_peaks_and_splash(&mut c), None);
        assert!(c.peaks.is_empty());
    }

    #[test]
    fn splash_identical_to_mona() {
        // Real MoNA022203 spectrum (2-Hydroxycyclohexane-1-carboxyl-CoA): MoNA itself gives its SPLASH in the
        // file ("SPLASH=splash10-000i-0009400030-650e414c79d0b4a3cc98"). Reference independent of FragHub.
        let mut s = spec(&[(894.19057, 40.040040), (387.19482, 100.0), (428.03724, 45.045045), (508.00357, 5.005005),
                           (467.16115, 5.005005), (485.17171, 5.005005), (285.12673, 5.005005), (136.06232, 5.005005)]);
        assert_eq!(clean_peaks_and_splash(&mut s).as_deref(), Some("splash10-000i-0009400030-650e414c79d0b4a3cc98"));
        // MoNA022998 (same file): "SPLASH=splash10-0006-3000490000-6f61dc84e787f971cf98"
        let mut s = spec(&[(1049.20589, 40.040040), (542.21014, 100.0), (428.03724, 45.045045), (508.00357, 5.005005),
                           (622.17647, 5.005005), (640.18704, 5.005005), (440.14206, 5.005005), (136.06232, 5.005005)]);
        assert_eq!(clean_peaks_and_splash(&mut s).as_deref(), Some("splash10-0006-3000490000-6f61dc84e787f971cf98"));
        // The order of the peaks and the intensity scale do not change the SPLASH
        let mut a = spec(&[(100.1, 50.0), (150.2, 100.0), (200.3, 20.0)]);
        let mut b = spec(&[(200.3, 2.0), (100.1, 5.0), (150.2, 10.0)]);
        assert_eq!(clean_peaks_and_splash(&mut a), clean_peaks_and_splash(&mut b));
    }

    #[test]
    fn splash_of_a_cleaned_peak_list() {
        // Same result as the computation done at reading time, on the same peaks; empty list: no SPLASH
        let peaks = [(100.1, 50.0), (150.2, 100.0), (200.3, 20.0)];
        let mut s = spec(&peaks);
        assert_eq!(splash_of_peaks(&peaks), clean_peaks_and_splash(&mut s));
        assert_eq!(splash_of_peaks(&[]), None);
        // A peak removed by a filter: the SPLASH changes (which is why it is recomputed after cleaning)
        assert_ne!(splash_of_peaks(&peaks), splash_of_peaks(&peaks[..2]));
    }
}
