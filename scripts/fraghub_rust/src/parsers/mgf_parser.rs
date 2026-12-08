// src/parsers/mgf_parser.rs

use pyo3::prelude::*;
use crate::spectrum::Spectrum;
use rayon::prelude::*;
use std::collections::HashMap;
use crate::parsers::raw_metadata::RawMetadata;

// 1. The structure used to pass data between CPU cores without blocking Python
/// Internal structure for multithreading.
///
/// For a Python developer: in Python, objects created in different processes
/// must be serialised (Pickle) to be sent back to the main process, which is very slow.
/// In Rust, this structure is passed between threads (CPU cores) extremely quickly
/// and without unnecessary memory copies.
struct ParsedSpectrum {
    metadata: RawMetadata, // raw fields, in file order
    peaks: Vec<Vec<f64>>,
}

/// Main MGF parsing function, using Rayon.
///
/// # Arguments
/// * `py` (Python) : The PyO3 token.
/// * `final_mgf` (Vec<String>) : The raw MGF spectra.
/// * `keys_dict` (HashMap<String, String>) : Key mapping.
/// * `keys_list` (Vec<String>) : List of keys to keep.
/// * `progress_callback` (Option<PyObject>) : Progress callback.
/// * `total_items_callback` (Option<PyObject>) : Total callback.
/// * `prefix_callback` (Option<PyObject>) : Prefix callback.
/// * `item_type_callback` (Option<PyObject>) : Type callback.
///
/// # Returns
/// * `PyResult<Vec<Spectrum>>` : The list of parsed spectra.
pub fn mgf_to_dict_processing(
    py: Python,
    final_mgf: Vec<String>,
    keys_dict: HashMap<String, String>,
    keys_list: Vec<String>,
    db_name: String,
    progress_callback: Option<PyObject>,
    total_items_callback: Option<PyObject>,
    prefix_callback: Option<PyObject>,
    item_type_callback: Option<PyObject>,
) -> PyResult<Vec<Spectrum>> {
    let total = final_mgf.len();
    if let Some(cb) = &total_items_callback { cb.call1(py, (total, 0))?; }
    if let Some(cb) = &prefix_callback { cb.call1(py, ("Parsing MGF spectrums:",))?; }
    if let Some(cb) = &item_type_callback { cb.call1(py, ("spectra",))?; }

    let mut result_list = Vec::new();
    let mut processed = 0;

    // Split into chunks as in your Python version
    let chunk_size = 2000;

    // Raw texts consumed chunk by chunk: each chunk is freed as soon as it is read (previously, the whole file
    // stayed in memory until the end of reading, on top of the spectra read)
    let mut remaining = final_mgf.into_iter();
    loop {
        crate::stop::check()?; // stop requested (stop.rs)
        let chunk: Vec<String> = remaining.by_ref().take(chunk_size).collect();
        if chunk.is_empty() {
            break;
        }

        // ====================================================================
        // STEP 1: PURE RUST MULTITHREADING (equivalent of ThreadPoolExecutor)
        // ====================================================================
        let parsed_chunk: Vec<ParsedSpectrum> = chunk.par_iter().filter_map(|spectrum| {
            // Warning: make sure the "?" has been removed in globals_vars.rs
            // for METADATA_PEAK_LIST_SPLIT_PATTERN_MGF as discussed earlier!
            {
                // Spectrum without peaks: metadata read, empty peak list; it is then deleted with the reason
                // "peaks list is empty" (written to DELETED_SPECTRUMS) instead of being dropped here without a trace.
                let caps = crate::globals_vars::METADATA_PEAK_LIST_SPLIT_PATTERN_MGF.captures(spectrum);
                let peaks_str = caps.as_ref().and_then(|c| c.get(2)).map_or("", |m| m.as_str());
                // Without peaks, the whole block (up to its last line, even without a final line break)
                let metadata_str = if peaks_str.trim().is_empty() { spectrum.as_str() }
                    else { caps.as_ref().and_then(|c| c.get(1)).map_or(spectrum.as_str(), |m| m.as_str()) };

                if !metadata_str.trim().is_empty() {
                    let mut metadata_dict = RawMetadata::default();
                    let mut real_fields = 0usize;

                    // Metadata extraction
                    for m in crate::globals_vars::METADATA_PATTERN_MGF.captures_iter(metadata_str) {
                        let k_raw = m.get(1).unwrap().as_str();
                        let v_raw = m.get(2).unwrap().as_str();

                        let k = crate::globals_vars::METADATA_FIELDS_NAME_PATTERN.replace_all(k_raw, "").to_lowercase().trim().to_string();
                        if k != "filename" && k != "filehash" { real_fields += 1; }
                        let v = crate::globals_vars::METADATA_STRIP_VALUE_PATTERN.replace_all(v_raw, "").to_string();
                        metadata_dict.insert(k, v);
                    }

                    // At least one field besides the file name and hash (added by the reader)
                    if real_fields > 0 {
                        let mut peaks_array = Vec::new();

                        // Peak extraction
                        for (mz, int) in crate::globals_vars::peak_pairs(peaks_str) {
                            let mz = mz.replace(",", ".").parse::<f64>().unwrap_or(0.0);
                            let int = int.replace(",", ".").parse::<f64>().unwrap_or(0.0);
                            peaks_array.push(vec![mz, int]);
                        }

                        // Metadata present: spectrum kept, even without peaks (deleted later with its reason)
                        return Some(ParsedSpectrum { metadata: metadata_dict, peaks: peaks_array });
                    }
                }
            }
            None // Equivalent of "if not metadata or not peak_list: return None"
        }).collect();

        // ====================================================================
        // STEP 2: Mapping and dictionary creation (RUST NATIVE)
        // ====================================================================
        for parsed in parsed_chunk {
            let mut spec = Spectrum::default();

            // Renaming to FragHub keys: if two fields give the same key, the first one in the file wins
            parsed.metadata.map_into(&keys_dict, |mapped| keys_list.iter().any(|k| k == mapped), &mut spec.metadata);
            spec.metadata.insert("DATABASE_NAME".to_string(), db_name.clone());

            // Adding the peak list
            spec.peaks = parsed.peaks.into_iter().map(|p| (p[0], p[1])).collect();

            // Filling in missing keys
            for key in &keys_list {
                if !spec.metadata.contains_key(key) && key != "PEAKS_LIST" { 
                    spec.metadata.insert(key.clone(), "".to_string()); 
                }
            }

            result_list.push(spec);
        }

        // ====================================================================
        // STEP 3: VUE.JS PROGRESS BAR UPDATE
        // ====================================================================
        processed += chunk.len();
        if let Some(cb) = &progress_callback { cb.call1(py, (processed,))?; }
    }

    Ok(result_list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loaders::test_support::with_py;

    /// Spectra read from blocks as given by the MGF reader (file name and hash at the top,
    /// without the END IONS line)
    fn parse(blocks: &[&str]) -> Vec<Spectrum> {
        let keys: HashMap<String, String> = [("filename", "FILENAME"), ("filehash", "FILEHASH"), ("name", "NAME"),
            ("pepmass", "PRECURSORMZ"), ("spectrumid", "SPECTRUMID"), ("smiles", "SMILES"), ("ionmode", "IONMODE"),
            ("scans", "SCANS")].iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let list: Vec<String> = ["FILENAME", "FILEHASH", "NAME", "PRECURSORMZ", "SPECTRUMID", "SMILES", "IONMODE", "RT",
            "PEAKS_LIST"].iter().map(|s| s.to_string()).collect();
        let blocks: Vec<String> = blocks.iter().map(|b| format!("FILENAME=lib.mgf\nFILEHASH=h\nBEGIN IONS\n{b}")).collect();
        with_py(|py| mgf_to_dict_processing(py, blocks, keys, list, "GNPS".to_string(), None, None, None, None)).unwrap()
    }

    #[test]
    fn fields_renamed_and_peaks_read() {
        // Real excerpt from the GNPS MGF (CCMSLIB00000001547); peaks separated by a space or a tab
        let out = parse(&["PEPMASS=981.54\nCHARGE=0\nMSLEVEL=2\nIONMODE=Positive\nNAME=3-Des-Microcystein_LR M+H\nSMILES=CC(C)CC1NC(=O)C(C)NC(=O)C(=C)N(C)C(=O)CCC\nSPECTRUMID=CCMSLIB00000001547\nSCANS=1\n289.286377\t8068.0\n295.545288 22507.0\n298.489624 3925.0"]);
        assert_eq!(out.len(), 1);
        let m = &out[0].metadata;
        assert_eq!(m["NAME"], "3-Des-Microcystein_LR M+H");
        assert_eq!(m["PRECURSORMZ"], "981.54");
        assert_eq!(m["SPECTRUMID"], "CCMSLIB00000001547");
        assert_eq!(m["IONMODE"], "Positive");
        assert_eq!(m["FILENAME"], "lib.mgf");
        assert_eq!(m["FILEHASH"], "h");
        assert_eq!(m["DATABASE_NAME"], "GNPS");
        // Expected field missing from the file: empty. Fields outside the list (CHARGE, MSLEVEL, SCANS): not kept
        assert_eq!(m["RT"], "");
        assert!(!m.contains_key("SCANS") && !m.contains_key("CHARGE") && !m.contains_key("MSLEVEL"));
        assert_eq!(out[0].peaks, vec![(289.286377, 8068.0), (295.545288, 22507.0), (298.489624, 3925.0)]);
    }

    #[test]
    fn peaks_in_scientific_notation() {
        // Upper or lower case, with or without sign; decimal comma in the intensity; "m/z:intensity"
        let out = parse(&["NAME=X\n1.0012E+02 1.5E+05\n2.5e2 3e-1\n300 2E3\n350.5 12,5\n400.25:7"]);
        assert_eq!(out[0].peaks, vec![(100.12, 150000.0), (250.0, 0.3), (300.0, 2000.0), (350.5, 12.5), (400.25, 7.0)]);
        // Decimal comma in the m/z too (previously: no peak read, spectrum deleted)
        let out = parse(&["NAME=X\n56,0495 20\n69,0447\t15,5\n83.0604 10"]);
        assert_eq!(out[0].peaks, vec![(56.0495, 20.0), (69.0447, 15.5), (83.0604, 10.0)]);
    }

    #[test]
    fn spectrum_without_peaks_kept_to_be_deleted_with_its_reason() {
        // Metadata without peaks: spectrum kept with an empty list (deleted later, "peaks list is empty")
        let out = parse(&["NAME=X\nSPECTRUMID=CCMSLIB1", "NAME=Y\nPEPMASS=100.5\n50.1 3"]);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].metadata["SPECTRUMID"], "CCMSLIB1");
        assert!(out[0].peaks.is_empty());
        assert_eq!(out[1].peaks, vec![(50.1, 3.0)]);
        // Block without any field (only the file name and hash added by the reader): not a spectrum
        assert!(parse(&[""]).is_empty());
        assert!(parse(&["50.1 3\n60.2 4"]).is_empty());
    }

    #[test]
    fn one_spectrum_per_block_in_file_order() {
        // More blocks than one read chunk (2000): none lost, order kept
        let blocks: Vec<String> = (0..4100).map(|i| format!("NAME=S{i}\n{}.5 1", i + 50)).collect();
        let refs: Vec<&str> = blocks.iter().map(|s| s.as_str()).collect();
        let out = parse(&refs);
        assert_eq!(out.len(), 4100);
        assert!(out.iter().enumerate().all(|(i, s)| s.metadata["NAME"] == format!("S{i}") && s.peaks == vec![(i as f64 + 50.5, 1.0)]));
    }
}
