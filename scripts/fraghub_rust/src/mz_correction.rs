// src/mz_correction.rs
use pyo3::prelude::*;
use rayon::prelude::*;

use crate::deletion_report::DeletionReport;
use crate::adduct_mass_calculator;
use crate::spectrum::Spectrum;

/// Deletion reasons of this step. Before, the spectra deleted here were only counted in the
/// report and appeared in no DELETED_SPECTRUMS file (~36,500 spectra on the 20 % sample).
pub const MZ_NO_MATCHING_ADDUCT_REASON: &str =
    "spectrum deleted because its precursor m/z matches neither its adduct nor any other adduct of its ionization mode";
pub const LOW_RESOLUTION_MS2_REASON: &str =
    "spectrum deleted because its most intense fragments have fewer than 3 decimals (low resolution MS2)";
pub const MS2_CHEMICAL_CRASH_REASON: &str =
    "spectrum deleted because none of its most intense precise fragments can be explained by the precursor formula (MS2 chemical crash test)";

/// Standalone orchestrator step (STEP 6.5): Mass & Adduct Correction
///
/// Recomputes the exact mass and corrects the adduct if the experimental mass deviates too much.
pub fn mz_correction_processing(
    py: Python,
    spectrum_list: Vec<Spectrum>,
    deletion_report: &mut DeletionReport,
    output_directory: &str,
    ordered_columns: &[String],
    update: bool,
    // low_resolution_ms2 filter of the Filters tab (active by default): false = no spectrum deleted for
    // low resolution; its spectra then pass the crash test without being tested (no precise peak).
    low_resolution: bool,
    // ms2_chemical_crash_test filter of the Filters tab (active by default): false = no spectrum deleted
    // by the chemical crash test.
    crash_test: bool,
    progress_callback: Option<PyObject>,
    total_items_callback: Option<PyObject>,
    prefix_callback: Option<PyObject>,
    item_type_callback: Option<PyObject>,
) -> PyResult<Vec<Spectrum>> {
    
    let total_items = spectrum_list.len();
    if let Some(cb) = &total_items_callback {
        cb.call1(py, (total_items,))?;
    }
    if let Some(cb) = &prefix_callback {
        cb.call1(py, ("Mass & Adduct Correction",))?;
    }
    if let Some(cb) = &item_type_callback {
        cb.call1(py, ("spectra",))?;
    }
    if let Some(cb) = &progress_callback {
        cb.call1(py, (0,))?;
    }

    let (adduct_massdiff_pos, adduct_massdiff_neg) = {
        let state = crate::global_state::STATE.read().unwrap();
        (state.adduct_massdiff_dict_pos.clone(), state.adduct_massdiff_dict_neg.clone())
    };

    let batch_size = 1000;
    let mut all_processed = Vec::with_capacity(total_items);
    let mut total_processed = 0;
    
    let mut skipped_empty_formula = 0;
    let mut skipped_theorical_0 = 0;
    let mut skipped_mz_range = 0;
    // Deleted spectra, by reason (in order of first appearance), written at the end into DELETED_SPECTRUMS
    let mut deleted: Vec<(String, Vec<std::collections::HashMap<String, String>>)> = Vec::new();
    
    // The spectra are MOVED batch by batch (not copied): before, each spectrum was copied and the original
    // list stayed whole until the end of the step, next to the corrected list (twice the memory).
    let mut remaining = spectrum_list.into_iter();
    loop {
        crate::stop::check()?; // stop requested (stop.rs)
        let chunk: Vec<Spectrum> = remaining.by_ref().take(batch_size).collect();
        if chunk.is_empty() {
            break;
        }
        let chunk_len = chunk.len();
        py.allow_threads(|| {
            let processed_chunk: Vec<Result<Spectrum, (&'static str, Spectrum)>> = chunk.into_par_iter().map(|spec| {
                let mut new_spec = spec;
                
                let formula = new_spec.metadata.get("FORMULA").cloned().unwrap_or_default();
                let precursor_type = new_spec.metadata.get("PRECURSORTYPE").cloned().unwrap_or_default();
                let ion_mode = new_spec.metadata.get("IONMODE").cloned().unwrap_or_default();
                
                let precursor_mz_str = new_spec.metadata.get("PRECURSORMZ").cloned().unwrap_or_default();
                let author_mz = precursor_mz_str.parse::<f64>().unwrap_or(0.0);
                
                let mut final_formula = String::new();
                let existing_precursor_formula = new_spec.metadata.get("PRECURSOR_FORMULA").cloned().unwrap_or_default();

                if !formula.is_empty() && !precursor_type.is_empty() && author_mz != 0.0 {
                    let precursor_formula = adduct_mass_calculator::apply_adduct_to_formula(&formula, &precursor_type);
                    let theorical_mz = adduct_mass_calculator::compute_mz(&precursor_formula).unwrap_or(0.0);
                    
                    if theorical_mz != 0.0 {
                        let delta = (author_mz - theorical_mz).abs();
                        
                        if delta <= 2.0 {
                            new_spec.metadata.insert("PRECURSOR_FORMULA".to_string(), precursor_formula.clone());
                            new_spec.metadata.insert("EXACT_MASS_RDKit".to_string(), theorical_mz.to_string());
                            final_formula = precursor_formula;
                        } else {
                            // Look for a better adduct
                            let adduct_dict = if ion_mode == "positive" { &adduct_massdiff_pos } else { &adduct_massdiff_neg };
                            
                            // Evaluate every candidate adduct, then keep the closest one (difference < 1.0).
                            // On a tie (e.g. [M+Cl]- and [2M+2Cl]2- have exactly the same m/z),
                            // keep the simplest adduct: see best_candidate. Before, the tie was
                            // broken by the HashMap iteration order, random on each run.
                            let mut candidates: Vec<(f64, &String, String, f64)> = Vec::new();
                            for candidate_adduct in adduct_dict.keys() {
                                let cand_formula = adduct_mass_calculator::apply_adduct_to_formula(&formula, candidate_adduct);
                                if cand_formula.is_empty() { continue; }

                                if let Some(cand_mz) = adduct_mass_calculator::compute_mz(&cand_formula) {
                                    let cand_delta = (author_mz - cand_mz).abs();
                                    candidates.push((cand_delta, candidate_adduct, cand_formula, cand_mz));
                                }
                            }
                            let best = best_candidate(&candidates, 1.0);
                            let best_adduct = best.map(|c| c.1.clone());
                            let (best_precursor_formula, best_mz) = best.map(|c| (c.2.clone(), c.3)).unwrap_or_default();

                            match best_adduct {
                                Some(new_adduct) => {
                                    new_spec.metadata.insert("PRECURSORTYPE".to_string(), new_adduct);
                                    new_spec.metadata.insert("PRECURSOR_FORMULA".to_string(), best_precursor_formula.clone());
                                    new_spec.metadata.insert("EXACT_MASS_RDKit".to_string(), best_mz.to_string());
                                    final_formula = best_precursor_formula;
                                },
                                None => {
                                    return Err(("bad_adduct", new_spec));
                                }
                            }
                        }
                    }
                }

                // Fallback: If we couldn't compute a final formula (because FORMULA is missing or adduct failed)
                // but we already have a PRECURSOR_FORMULA from a previous step, use it for MS2 verification!
                if final_formula.is_empty() && !existing_precursor_formula.is_empty() && existing_precursor_formula != "nan" {
                    final_formula = existing_precursor_formula;
                }
                
                // If STILL empty, it means we have no valid formula to test MS2 against. Skip crash test safely.
                if final_formula.is_empty() {
                    return Ok(new_spec);
                }

                // ==========================================
                // STEP 5: MS2 CHECK & CRASH TEST
                // ==========================================
                
                let precursor_mz_val = new_spec.metadata.get("PRECURSORMZ").and_then(|v| v.parse::<f64>().ok());
                let mut z_prec = 1;
                if final_formula.contains("]") {
                    let suffix = final_formula.split("]").last().unwrap_or("");
                    let charge_str: String = suffix.chars().filter(|c| c.is_digit(10)).collect();
                    if !charge_str.is_empty() {
                        z_prec = charge_str.parse::<u32>().unwrap_or(1);
                    }
                }

                // Exclude peaks close to the precursor (DELTA_PRECURSOR = 17.0 Th)
                // and extract the number of significant decimals
                let mut valid_peaks = Vec::new();
                for &(mz, int) in &new_spec.peaks {
                    if let Some(pmz) = precursor_mz_val {
                        if (mz - pmz).abs() <= 17.0 { continue; }
                    }
                    
                    let mz_str = format!("{:.6}", mz);
                    let mut dec = 0;
                    if let Some(idx) = mz_str.find('.') {
                        let dec_part = mz_str[idx+1..].trim_end_matches('0');
                        dec = dec_part.len();
                    }
                    valid_peaks.push((mz, int, dec));
                }
                
                // Sort by decreasing intensity
                valid_peaks.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
                
                // Take the N_TOP = 2 most intense
                let top: Vec<&(f64, f64, usize)> = valid_peaks.iter().take(2).collect();
                
                if !top.is_empty() {
                    // Level 1: decimal check (MIN_DECIMALS = 3).
                    // Not for GC (single rule is_gc_spectrum): a GC-EI spectrum is nominal mass by nature.
                    // The crash test below still applies: it only uses peaks with 3 decimals or more.
                    let is_gc = crate::globals_vars::is_gc_spectrum(
                        crate::globals_vars::input_filename(&new_spec.metadata),
                        new_spec.metadata.get("INSTRUMENTTYPE").map(|s| s.as_str()).unwrap_or(""),
                    );
                    if low_resolution && !is_gc && top.iter().all(|p| p.2 < 3) {
                        return Err(("low_res", new_spec));
                    }
                    
                    // Level 2: Chemical Crash Test (PPM_TOL = 20.0)
                    let precise: Vec<&&(f64, f64, usize)> = top.iter().filter(|p| p.2 >= 3).collect();
                    let mut has_valid_peak = false;
                    
                    if !final_formula.is_empty() {
                        for &&(frag_mz, _, _) in &precise {
                            for z_f in 1..=z_prec {
                                let target_mass = frag_mz * (z_f as f64) + (z_f as f64) * 0.000548579909;
                                if crate::de_novo_calculation::is_valid_peak(&final_formula, target_mass, 20.0) {
                                    has_valid_peak = true;
                                    break;
                                }
                            }
                            if has_valid_peak { break; }
                        }
                    }
                    
                    if crash_test && !has_valid_peak && !precise.is_empty() && !final_formula.is_empty() {
                        return Err(("crash_test", new_spec));
                    }
                }

                Ok(new_spec)
            }).collect();
            
            for res in processed_chunk {
                let (code, spec) = match res {
                    Ok(valid_spec) => { all_processed.push(valid_spec); continue; }
                    Err(e) => e,
                };
                let reason = match code {
                    "bad_adduct" => { deletion_report.no_or_bad_adduct += 1; MZ_NO_MATCHING_ADDUCT_REASON }
                    "low_res" => { deletion_report.low_resolution_ms2 += 1; LOW_RESOLUTION_MS2_REASON }
                    "crash_test" => { deletion_report.ms2_chemical_crash += 1; MS2_CHEMICAL_CRASH_REASON }
                    "skip_formula" => { skipped_empty_formula += 1; continue; }
                    "skip_mz" => { skipped_theorical_0 += 1; continue; }
                    "skip_mz_range" => { skipped_mz_range += 1; continue; }
                    _ => continue,
                };
                // Peaks text written to the deletion file (it is no longer kept in the metadata)
                let peaks_list = crate::spectrum::peaks_list_text(&spec);
                let mut meta = spec.metadata;
                meta.insert("PEAKS_LIST".to_string(), peaks_list);
                meta.insert("DELETION_REASON".to_string(), reason.to_string());
                match deleted.iter_mut().find(|(r, _)| r == reason) {
                    Some((_, group)) => group.push(meta),
                    None => deleted.push((reason.to_string(), vec![meta])),
                }
            }
        });
        
        total_processed += chunk_len;
        if let Some(cb) = &progress_callback {
            cb.call1(py, (total_processed,))?;
        }
    }

    // Write the deletions, in the same format as the other DELETED_SPECTRUMS files
    if !deleted.is_empty() {
        let del_dir = std::path::Path::new(output_directory).join("DELETED_SPECTRUMS");
        std::fs::create_dir_all(&del_dir)?;
        let written = std::sync::atomic::AtomicUsize::new(0);
        py.allow_threads(|| crate::spectrum_cleaning::write_deletion_files(deleted, &del_dir, ordered_columns, update, &written));
    }

    Ok(all_processed)
}


/// m/z difference below which two adducts are considered tied (absorbs floating-point
/// rounding; far below any instrument precision).
const ADDUCT_TIE_TOLERANCE: f64 = 1e-9;

/// Order of preference between tied adducts: fewest M molecules, then lowest charge,
/// then alphabetical order. An adduct in an unrecognized format comes after the others.
fn adduct_simplicity(adduct: &str) -> (u32, u32, &str) {
    let (n, z) = adduct_mass_calculator::adduct_nmol_and_charge(adduct).unwrap_or((u32::MAX, u32::MAX));
    (n, z, adduct)
}

/// Picks the closest adduct among `candidates` (difference, adduct, formula, m/z), provided
/// the difference is < `max_delta`. Among tied adducts (within ADDUCT_TIE_TOLERANCE),
/// the simplest wins. The result does not depend on the order of the candidates.
fn best_candidate<'a, 'b>(candidates: &'a [(f64, &'b String, String, f64)], max_delta: f64) -> Option<&'a (f64, &'b String, String, f64)> {
    let min_delta = candidates.iter().map(|c| c.0).filter(|d| !d.is_nan()).fold(f64::INFINITY, f64::min);
    if !(min_delta < max_delta) {
        return None;
    }
    candidates.iter()
        .filter(|c| c.0 < max_delta && c.0 - min_delta <= ADDUCT_TIE_TOLERANCE)
        .min_by(|a, b| adduct_simplicity(a.1).cmp(&adduct_simplicity(b.1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cands(list: &[(f64, &str)]) -> Vec<(f64, String)> {
        list.iter().map(|(d, a)| (*d, a.to_string())).collect()
    }

    fn pick(list: &[(f64, &str)]) -> Option<String> {
        let owned = cands(list);
        let c: Vec<(f64, &String, String, f64)> = owned.iter().map(|(d, a)| (*d, a, String::new(), 0.0)).collect();
        best_candidate(&c, 1.0).map(|x| x.1.clone())
    }

    #[test]
    fn tie_simplest_adduct_wins() {
        assert_eq!(pick(&[(0.001, "[2M+2Cl]2-"), (0.001, "[M+Cl]-")]).as_deref(), Some("[M+Cl]-"));
        assert_eq!(pick(&[(0.001, "[M+Cl]-"), (0.001, "[2M+2Cl]2-")]).as_deref(), Some("[M+Cl]-"));
        // Tiny difference due to rounding: still considered a tie
        assert_eq!(pick(&[(0.001 + 1e-12, "[M+Cl]-"), (0.001, "[2M+2Cl]2-")]).as_deref(), Some("[M+Cl]-"));
    }

    #[test]
    fn closest_always_wins_without_tie() {
        assert_eq!(pick(&[(0.002, "[M+Cl]-"), (0.001, "[2M+2Cl]2-")]).as_deref(), Some("[2M+2Cl]2-"));
        assert_eq!(pick(&[(0.5, "[M-H]-"), (0.3, "[M+FA-H]-"), (0.9, "[M+Cl]-")]).as_deref(), Some("[M+FA-H]-"));
    }

    #[test]
    fn nothing_below_threshold_no_adduct() {
        assert_eq!(pick(&[(1.0, "[M-H]-"), (1.5, "[M+Cl]-")]), None);
        assert_eq!(pick(&[]), None);
    }

    #[test]
    fn result_independent_of_order() {
        let base = [(0.004, "[M-H]-"), (0.001, "[2M+2Cl]2-"), (0.001, "[M+Cl]-"), (0.001, "[3M+3Cl]3-"), (0.2, "[M+FA-H]-")];
        let expected = pick(&base);
        let mut v = base.to_vec();
        for i in 0..v.len() {
            v.rotate_left(1);
            assert_eq!(pick(&v), expected, "order {i}");
            v.reverse();
            assert_eq!(pick(&v), expected, "reversed order {i}");
        }
        assert_eq!(expected.as_deref(), Some("[M+Cl]-"));
    }
}
