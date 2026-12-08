// src/parsers/msp_parser.rs
use pyo3::prelude::*;
use crate::spectrum::Spectrum;
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use crate::parsers::raw_metadata::RawMetadata;
use once_cell::sync::Lazy;
use regex::Regex;
use std::borrow::Cow;


/// Internal structure for MSP multithreading.
///
/// For a Python developer: note the `Vec<(f64, f64)>` instead of a list of lists `[[f64, f64]]`.
/// In Rust, `(f64, f64)` tuples are stored contiguously (next to each other)
/// in RAM, which avoids memory fragmentation and drastically speeds up access.
struct ParsedSpectrum {
    metadata: RawMetadata, // raw fields, in file order
    peaks: Vec<(f64, f64)>, // <-- TUPLES: no more memory fragmentation!
}

/// Reads a decimal number that may use a comma (e.g. "12,5").
///
/// Same result as `s.replace(",", ".").parse::<f64>().unwrap_or(0.0)`, but without creating
/// a new string when there is no comma (the case for almost all peaks).
fn parse_decimal(s: &str) -> f64 {
    if s.contains(',') {
        s.replace(",", ".").parse::<f64>().unwrap_or(0.0)
    } else {
        s.parse::<f64>().unwrap_or(0.0)
    }
}

/// Peak line in NIST format: several peaks separated by ";" (`85 999; 86 23; 87 5;`), each peak
/// possibly carrying an annotation in quotes (`85 999 "C5H9+";`).
/// Value that starts with another field name: "CCS: 123" in the line "RETENTIONTIME: CCS: 123".
// The ":" of the second field must be followed by a space or the end of the line, like a real MSP field:
// "LINKS: INCHIKEY:CTXQ...; CAS:..." (MassBank RIKEN) is not split (it used to replace the spectrum's InChIKey).
static SECOND_FIELD: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\s*([A-Za-z][A-Za-z0-9_]*):(?:[ \t]+(.*))?$").unwrap());

/// If the value of an MSP field starts with a KNOWN field name (key_to_convert.csv) followed by ":",
/// returns that second field and its value. Ordinary text ("PC 34:1", "12:30", a URL...) is not split:
/// its start is not a known field name.
fn second_field_on_line(value: &str, keys_dict: &HashMap<String, String>) -> Option<(String, String)> {
    let caps = SECOND_FIELD.captures(value)?;
    let key = caps.get(1)?.as_str();
    if keys_dict.contains_key(&key.to_lowercase()) {
        Some((key.to_string(), caps.get(2).map_or("", |m| m.as_str()).to_string()))
    } else {
        None
    }
}

static NIST_PEAK_LINE: Lazy<Regex> = Lazy::new(|| {
    let num = r"-?\d+[.,]?\d*(?:[Ee][+-]?\d+)?";
    let pair = format!(r#"{num}(?:[ \t]+|:){num}(?:[ \t]+"[^"]*")?"#);
    Regex::new(&format!(r"^\s*(?:{pair}\s*;\s*)+(?:{pair}\s*;?\s*)?$")).unwrap()
});

/// Puts one peak per line in NIST-format lines (`85 999; 86 23;` -> `85 999` / `86 23`).
/// Previously, only the first peak of these lines was read. Other lines are untouched: a file
/// without ";" in its peaks is read exactly as before.
fn split_nist_peak_lines(peaks_str: &str) -> Cow<'_, str> {
    if !peaks_str.contains(';') {
        return Cow::Borrowed(peaks_str);
    }
    let mut out = String::with_capacity(peaks_str.len() + 16);
    for (i, line) in peaks_str.split('\n').enumerate() {
        if i > 0 { out.push('\n'); }
        if NIST_PEAK_LINE.is_match(line) {
            let parts: Vec<&str> = line.split(';').map(|p| p.trim()).filter(|p| !p.is_empty()).collect();
            out.push_str(&parts.join("\n"));
        } else {
            out.push_str(line);
        }
    }
    Cow::Owned(out)
}

/// Parses ONE MSP spectrum (text from the reader, with FILENAME / FILEHASH at the top): raw fields
/// (before renaming) and peaks. `None` if it is not a readable spectrum. Output of the parallel loop as
/// is, so that it can be tested.
fn parse_msp_spectrum(spectrum: &str, keys_dict: &HashMap<String, String>) -> Option<ParsedSpectrum> {
    {
        // Spectrum without peaks: the whole block is read as metadata, with an empty peak list. It is
        // then deleted with the reason "peaks list is empty" (written to DELETED_SPECTRUMS); previously, it was
        // dropped here without leaving a trace.
        let caps = crate::globals_vars::METADATA_PEAK_LIST_SPLIT_PATTERN_MSP.captures(spectrum);
        let peaks_str = caps.as_ref().and_then(|c| c.get(2)).map_or("", |m| m.as_str());
        // Without peaks, the whole block (up to its last line, even without a final line break)
        let metadata_str = if peaks_str.trim().is_empty() { spectrum }
            else { caps.as_ref().and_then(|c| c.get(1)).map_or(spectrum, |m| m.as_str()) };

        if !metadata_str.trim().is_empty() {
            let mut metadata_matches = Vec::new();
            for m in crate::globals_vars::METADATA_PATTERN_MSP.captures_iter(metadata_str) {
                metadata_matches.push((m.get(1).unwrap().as_str().to_string(), m.get(2).unwrap().as_str().to_string()));
            }
            // At least one field besides the file name and hash (added by the reader): otherwise it
            // is not a spectrum (stray text, empty block)
            if !metadata_matches.iter().any(|(k, _)| !matches!(k.trim().to_lowercase().as_str(), "filename" | "filehash")) {
                return None;
            }

            let mut new_matches = Vec::new();
            // Positions (in new_matches) of the fields read INSIDE the Comments field
            let mut from_comments: HashSet<usize> = HashSet::new();
            let mut valid_comments = true;
            for (k, v) in metadata_matches {
                if crate::globals_vars::COMMENT_PATTERN.is_match(&k) {
                    new_matches.push((k.clone(), v.clone()));
                    if v.contains("=") {
                        let mut found_sub = false;
                        for sub_m in crate::globals_vars::SUB_FIELDS_PATTERN.captures_iter(&v) {
                            let mut g_k = String::new();
                            let mut g_v = String::new();
                            let mut count = 0;
                            for i in 1..sub_m.len() {
                                if let Some(grp) = sub_m.get(i) {
                                    if !grp.as_str().is_empty() {
                                        if count == 0 { g_k = grp.as_str().to_string(); count += 1; }
                                        else if count == 1 { g_v = grp.as_str().to_string(); count += 1; break; }
                                    }
                                }
                            }
                            if count == 2 {
                                from_comments.insert(new_matches.len());
                                new_matches.push((g_k, g_v));
                                found_sub = true;
                            }
                        }
                        if !found_sub { valid_comments = false; break; }
                    }
                } else if let Some((k2, v2)) = second_field_on_line(&v, &keys_dict) {
                    // Two fields on the same line (GNPS MSP: "RETENTIONTIME: CCS: "): previously,
                    // RETENTIONTIME was "CCS: "
                    new_matches.push((k, String::new()));
                    new_matches.push((k2, v2));
                } else { new_matches.push((k, v)); }
            }

            if valid_comments && !new_matches.is_empty() {
                let mut metadata_dict = RawMetadata::default();
                // "computed" fields (MoNA: "computed SMILES=...", recomputed by MoNA): kept
                // only when the original value is missing, as in JSON (previously: dropped)
                let mut computed: Vec<(String, String)> = Vec::new();
                let fields: Vec<(bool, String, String)> = new_matches.into_iter().map(|(k_raw, v_raw)| {
                    let is_computed = crate::globals_vars::COMPUTED_PATTERN.is_match(&k_raw);
                    let k_raw = if is_computed { crate::globals_vars::COMPUTED_PATTERN.replace_all(&k_raw, "").into_owned() } else { k_raw };
                    let k = crate::globals_vars::METADATA_FIELDS_NAME_PATTERN.replace_all(&k_raw, "").to_lowercase().trim().to_string();
                    let v = crate::globals_vars::METADATA_STRIP_VALUE_PATTERN.replace_all(&v_raw, "").to_string();
                    (is_computed, k, v)
                }).collect();
                // MoNA MSP: the "PrecursorMZ:" line sometimes gives the COMPUTED mass of the adduct (same text as a
                // "computed [2M-H]-=..." in the Comments), the measured mass being in the Comments ("pepmass=...").
                // A precursor m/z value identical to a computed value is therefore treated as computed:
                // kept only when there is no original value (as in JSON, where MoNA marks it "computed").
                let computed_values: HashSet<&str> = fields.iter()
                    .filter(|(c, _, _)| *c).map(|(_, _, v)| v.trim()).filter(|v| !v.is_empty()).collect();
                // MoNA MSP (recognised by its "MoNA Rating" field in the Comments): the "ExactMass:" line gives the
                // mass COMPUTED by MoNA ("total exact mass", marked "computed" in JSON); the submitter's original
                // mass is in the Comments ("exact mass=..."). If it is there, the header line is only
                // a fallback (as in JSON). Other MSP files are not affected.
                let is_mona = from_comments.iter().any(|&i| fields.get(i).map_or(false, |(_, k, _)| k == "mona rating"));
                let maps_to = |k: &str, key: &str| keys_dict.get(k).map_or(false, |m| m == key);
                let exactmass_in_comments = is_mona && fields.iter().enumerate()
                    .any(|(i, (c, k, v))| from_comments.contains(&i) && !*c && maps_to(k, "EXACTMASS") && !v.trim().is_empty());
                let mut moved: Vec<(String, String)> = Vec::new();
                for (idx, (is_computed, k, v)) in fields.iter().enumerate() {
                    let same_as_computed = !*is_computed && !computed_values.is_empty()
                        && maps_to(k, "PRECURSORMZ")
                        && computed_values.contains(v.trim());
                    let mona_header_exactmass = exactmass_in_comments && !*is_computed && !from_comments.contains(&idx)
                        && maps_to(k, "EXACTMASS");
                    let same_as_computed = same_as_computed || mona_header_exactmass;
                    if *is_computed {
                        computed.push((k.clone(), v.clone()));
                    } else if same_as_computed {
                        moved.push((k.clone(), v.clone()));
                    } else {
                        metadata_dict.insert(k.clone(), v.clone());
                    }
                }
                // Disguised computed values first (same place as before among the fallbacks), then the "computed" ones
                moved.extend(computed);
                let computed = moved;
                for (k, v) in computed {
                    metadata_dict.insert_if_absent(k, v);
                }

                let mut peaks_array = Vec::new();
                let peaks_str = split_nist_peak_lines(peaks_str);
                for (mz, int) in crate::globals_vars::peak_pairs(&peaks_str) {
                    peaks_array.push((parse_decimal(mz), parse_decimal(int))); // ✅ TUPLE INSTEAD OF A VEC
                }

                return Some(ParsedSpectrum { metadata: metadata_dict, peaks: peaks_array });
            }
        }
    }
    None
}

/// Main MSP parsing function, using Rayon.
///
/// For a Python developer: `filter_map` combined with `par_iter` acts like a multi-threaded list 
/// comprehension that automatically drops `None` values. This avoids having to manually 
/// filter out the "bad" spectra at the end.
///
/// # Arguments
/// * `py` (Python) : The PyO3 token.
/// * `rust_strings` (Vec<String>) : The raw MSP spectra.
/// * `keys_dict` (HashMap<String, String>) : Key mapping.
/// * `keys_list` (Vec<String>) : List of keys to keep.
/// * `progress_callback` (Option<PyObject>) : Progress callback.
/// * `total_items_callback` (Option<PyObject>) : Total callback.
/// * `prefix_callback` (Option<PyObject>) : Prefix callback.
/// * `item_type_callback` (Option<PyObject>) : Type callback.
///
/// # Returns
/// * `PyResult<Vec<Spectrum>>` : The list of parsed spectra.
pub fn msp_to_dict_processing(
    py: Python,
    rust_strings: Vec<String>,
    keys_dict: HashMap<String, String>,
    keys_list: Vec<String>,
    db_name: String,
    progress_callback: Option<PyObject>,
    total_items_callback: Option<PyObject>,
    prefix_callback: Option<PyObject>,
    item_type_callback: Option<PyObject>,
) -> PyResult<Vec<Spectrum>> {



    let total = rust_strings.len();
    if let Some(cb) = &total_items_callback { let _ = cb.call1(py, (total, 0)); }
    if let Some(cb) = &prefix_callback { let _ = cb.call1(py, ("Parsing MSP spectra:",)); }
    if let Some(cb) = &item_type_callback { let _ = cb.call1(py, ("spectra",)); }

    let mut result_list = Vec::new();
    let mut processed = 0;
    let chunk_size = 2000;
    // Set of keys to keep: same answer as keys_list.contains(), without scanning the list for each field
    let keys_set: HashSet<&str> = keys_list.iter().map(|s| s.as_str()).collect();

    // Raw texts consumed chunk by chunk: each chunk is freed as soon as it is read (previously, the whole file
    // stayed in memory until the end of reading, on top of the spectra read)
    let mut remaining = rust_strings.into_iter();
    loop {
        crate::stop::check()?; // stop requested (stop.rs)
        let chunk: Vec<String> = remaining.by_ref().take(chunk_size).collect();
        if chunk.is_empty() {
            break;
        }

        let parsed_chunk: Vec<ParsedSpectrum> = py.allow_threads(|| {
            chunk.par_iter().filter_map(|spectrum| parse_msp_spectrum(spectrum, &keys_dict)).collect()
        });

        for parsed in parsed_chunk {
            let mut spec = Spectrum::default();
            // Renaming to FragHub keys: if two fields give the same key, the first one in the file wins
            parsed.metadata.map_into(&keys_dict, |mapped| keys_set.contains(mapped), &mut spec.metadata);
            spec.metadata.insert("DATABASE_NAME".to_string(), db_name.clone());

            spec.peaks = parsed.peaks;

            for key in &keys_list {
                if !spec.metadata.contains_key(key) && key != "PEAKS_LIST" { 
                    spec.metadata.insert(key.clone(), "".to_string()); 
                }
            }

            result_list.push(spec);
        }

        processed += chunk.len();
        if let Some(cb) = &progress_callback { let _ = cb.call1(py, (processed,)); }
        py.allow_threads(|| { std::thread::sleep(std::time::Duration::from_millis(1)); });
    }

    Ok(result_list)
}

#[cfg(test)]
mod tests {
    use super::parse_decimal;
    use super::split_nist_peak_lines;
    use super::parse_msp_spectrum;
    use std::collections::HashMap;

    fn mapped(spectrum: &str, keys: &[(&str, &str)]) -> HashMap<String, String> {
        let k: HashMap<String, String> = keys.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let parsed = parse_msp_spectrum(spectrum, &k).expect("spectrum read");
        let mut out = HashMap::new();
        parsed.metadata.map_into(&k, |_| true, &mut out);
        out
    }

    #[test]
    fn spectrum_without_peaks_kept_to_be_deleted_with_its_reason() {
        let k: HashMap<String, String> = [("name", "NAME"), ("db", "SPECTRUMID")].iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        // Without peaks (with or without "Num Peaks: 0", with or without a final line break): read, empty peaks
        for spec in ["FILENAME: a.msp\nFILEHASH: h\nName: X\nDB#: CCMSLIB1\nNum Peaks: 0\n",
                     "FILENAME: a.msp\nFILEHASH: h\nName: X\nDB#: CCMSLIB1"] {
            let p = parse_msp_spectrum(spec, &k).expect("spectrum without peaks read");
            assert!(p.peaks.is_empty());
            let mut out = HashMap::new();
            p.metadata.map_into(&k, |_| true, &mut out);
            assert_eq!(out["SPECTRUMID"], "CCMSLIB1");
            assert_eq!(out["NAME"], "X");
        }
        // Block without any field (only the file name and hash added by the reader): not a spectrum
        assert!(parse_msp_spectrum("FILENAME: a.msp\nFILEHASH: h\n", &k).is_none());
        // Normal spectrum: unchanged
        let p = parse_msp_spectrum("FILENAME: a.msp\nName: X\nNum Peaks: 2\n100 3\n101 1\n", &k).unwrap();
        assert_eq!(p.peaks.len(), 2);
    }

    #[test]
    fn mona_msp_computed_as_fallback_like_json() {
        // Real excerpt from the MoNA MSP (WA002994): original SMILES and computed SMILES / InChI in Comments
        let spec = "FILENAME: mona.msp\nFILEHASH: h\nName: Cefuroxime\nDB#: WA002994\nComments: \"SMILES=CO/N=C(/C1=CC=CO1)\\C(=O)N\" \"computed SMILES=O=C(O)C1=C(COC(=N)O)\" \"computed InChI=InChI=1S/C16H16N4O8S/calcule\"\nNum Peaks: 2\n100 3.1\n101 1.2\n";
        let out = mapped(spec, &[("smiles", "SMILES"), ("inchi", "INCHI"), ("name", "NAME"), ("db", "SPECTRUMID")]);
        assert_eq!(out["SMILES"], "CO/N=C(/C1=CC=CO1)\\C(=O)N");
        assert_eq!(out["INCHI"], "InChI=1S/C16H16N4O8S/calcule");
        assert_eq!(out["SPECTRUMID"], "WA002994");
    }

    #[test]
    fn mona_msp_inchi_1_flag_does_not_overwrite_inchi() {
        // Real excerpt from the MoNA MSP (MoNA022204, octanoyl-CoA): the real InChI ("InChI=InChI=1S/...", with
        // stereochemistry) then the "inchi=1" flag in the Comments; previously, the flag overwrote it
        let spec = "FILENAME: mona.msp\nFILEHASH: h\nName: octanoyl-CoA; (Acyl-CoA); [M+H]+;\nDB#: MoNA022204\nInChIKey: KQMZYOXOBSXMII-AJIKYXGBSA-N\nComments: \"InChI=InChI=1S/C29H50N7O17P3S/c1-4-5/h16-18/t18-,22?,23+,24-,28-/m1/s1\" \"computed SMILES=O=C(SCCN=C(O)CCN=C(O)C(O)C(C)(C)COP(=O)(O)O)CCCCCCC\" \"molecular weight=894.22694\" \"inchi=1\" \"MoNA Rating=2.2\"\nNum Peaks: 2\n100 3.1\n101 1.2\n";
        let out = mapped(spec, &[("smiles", "SMILES"), ("inchi", "INCHI"), ("inchikey", "INCHIKEY"), ("db", "SPECTRUMID")]);
        assert_eq!(out["INCHI"], "InChI=1S/C29H50N7O17P3S/c1-4-5/h16-18/t18-,22?,23+,24-,28-/m1/s1");
        assert_eq!(out["INCHIKEY"], "KQMZYOXOBSXMII-AJIKYXGBSA-N");
        assert_eq!(out["SMILES"], "O=C(SCCN=C(O)CCN=C(O)C(O)C(C)(C)COP(=O)(O)O)CCCCCCC");
    }

    #[test]
    fn scientific_notation_kept_until_splash() {
        // Peaks in scientific notation (upper or lower case, with or without sign): read as numbers,
        // and kept by the removal of unusable peaks (only zero, negative or non-finite peaks are removed)
        let spec = "FILENAME: a.msp\nName: X\nNum Peaks: 5\n1.0012E+02 1.5E+05\n2.5e2 3e-1\n300 2E3\n350.5 0\n400 -1e2\n";
        let k: HashMap<String, String> = HashMap::new();
        let parsed = parse_msp_spectrum(spec, &k).unwrap();
        assert_eq!(parsed.peaks, vec![(100.12, 150000.0), (250.0, 0.3), (300.0, 2000.0), (350.5, 0.0), (400.0, -100.0)]);
        let kept = crate::peaks_filters::filters::remove_non_positive_peaks(parsed.peaks);
        assert_eq!(kept, vec![(100.12, 150000.0), (250.0, 0.3), (300.0, 2000.0)]);
    }

    #[test]
    fn precursormz_computed_by_mona_as_fallback() {
        // Real excerpt from the MoNA MSP (Enveda028909): PrecursorMZ = computed value of [2M-H]-, pepmass = measured
        let k = [("precursormz", "PRECURSORMZ"), ("pepmass", "PRECURSORMZ"), ("precursor m/z", "PRECURSORMZ"), ("db", "SPECTRUMID")];
        let spec = "FILENAME: mona.msp\nName: X\nDB#: Enveda028909\nPrecursor_type: [2M-H]-\nPrecursorMZ: 509.236536048\nComments: \"computed [M-H]-=254.114630024\" \"computed [2M-H]-=509.236536048\" \"pepmass=509.236763\"\nNum Peaks: 1\n100 1\n";
        assert_eq!(mapped(spec, &k)["PRECURSORMZ"], "509.236763");
        // No measured value in the Comments: the computed value stays (nothing lost)
        let spec2 = spec.replace(" \"pepmass=509.236763\"", "");
        assert_eq!(mapped(&spec2, &k)["PRECURSORMZ"], "509.236536048");
        // LipidBlast2022_006705: original PrecursorMZ, different from the computed value: kept
        let spec3 = "FILENAME: mona.msp\nName: X\nPrecursorMZ: 1746.20819\nComments: \"computed [M-H]-=1746.20873173\"\nNum Peaks: 1\n100 1\n";
        assert_eq!(mapped(spec3, &k)["PRECURSORMZ"], "1746.20819");
        // Without Comments: unchanged
        assert_eq!(mapped("FILENAME: a.msp\nName: X\nPrecursorMZ: 300.1\nNum Peaks: 1\n100 1\n", &k)["PRECURSORMZ"], "300.1");
    }

    #[test]
    fn mona_original_exactmass_taken_from_comments() {
        let k = [("exactmass", "EXACTMASS"), ("exact mass", "EXACTMASS"), ("db", "SPECTRUMID"), ("mona rating", "MONA_RATING")];
        // Real excerpt from the MoNA MSP (MoNA039726): ExactMass = computed mass, "exact mass=" = original mass
        let spec = "FILENAME: mona.msp\nName: X\nDB#: MoNA039726\nExactMass: 232.14947115799998\nComments: \"exact mass=232.149471\" \"MoNA Rating=5.0\"\nNum Peaks: 1\n100 1\n";
        assert_eq!(mapped(spec, &k)["EXACTMASS"], "232.149471");
        // No original mass in the Comments (LipidBlast2022_006705): the header line stays
        let spec2 = "FILENAME: mona.msp\nName: X\nExactMass: 1747.21600773\nComments: \"origin=a.msp\" \"MoNA Rating=5.0\"\nNum Peaks: 1\n100 1\n";
        assert_eq!(mapped(spec2, &k)["EXACTMASS"], "1747.21600773");
        // Other MSP (no "MoNA Rating"): unchanged, the header wins as before
        let spec3 = "FILENAME: a.msp\nName: X\nExactMass: 232.1494712\nComments: \"exact mass=232.15\"\nNum Peaks: 1\n100 1\n";
        assert_eq!(mapped(spec3, &k)["EXACTMASS"], "232.1494712");
    }

    #[test]
    fn two_fields_on_one_line() {
        // GNPS MSP: "RETENTIONTIME: CCS: "; then ordinary text with ":": not split
        let spec = "FILENAME: gnps.msp\nNAME: PC 34:1\nRETENTIONTIME: CCS: 189.9\nCOMMENTS: a\nNum Peaks: 1\n100 1\n";
        let out = mapped(spec, &[("retentiontime", "RT"), ("ccs", "COLLISIONALCROSSSECTION"), ("name", "NAME")]);
        assert_eq!(out["RT"], "");
        assert_eq!(out["COLLISIONALCROSSSECTION"], "189.9");
        assert_eq!(out["NAME"], "PC 34:1");
        let out = mapped("FILENAME: a.msp\nNAME: Truc\nRETENTIONTIME: 5.2\nNum Peaks: 1\n100 1\n", &[("retentiontime", "RT")]);
        assert_eq!(out["RT"], "5.2");
        // MassBank RIKEN (MSBNK-AAFC-AC000006): "INCHIKEY:" stuck to its value in LINKS is not a second field
        let spec = "FILENAME: mb.msp\nNAME: AAL toxin TB\nINCHIKEY: CTXQVLLVFBNZKL-YVEDVMJTSA-N\nLINKS: INCHIKEY:CTXQVLLVFBNZKL-YVEDVMJTSA-N; CAS:149849-90-1; PUBCHEM:CID:102004382\nNum Peaks: 1\n100 1\n";
        let out = mapped(spec, &[("inchikey", "INCHIKEY"), ("links", "LINKS"), ("name", "NAME")]);
        assert_eq!(out["INCHIKEY"], "CTXQVLLVFBNZKL-YVEDVMJTSA-N");
        assert_eq!(out["LINKS"], "INCHIKEY:CTXQVLLVFBNZKL-YVEDVMJTSA-N; CAS:149849-90-1; PUBCHEM:CID:102004382");
    }

    fn peaks(s: &str) -> Vec<(String, String)> {
        let s = split_nist_peak_lines(s);
        crate::globals_vars::peak_pairs(&s).map(|(mz, int)| (mz.to_string(), int.to_string())).collect()
    }

    /// Old peak pattern (before the decimal comma in the m/z), kept here to check that files
    /// without a comma in the m/z are read exactly as before
    fn old_pattern(s: &str) -> Vec<(String, String)> {
        let re = regex::Regex::new(r"(?:^|\n)(-?\d+\.?\d*(?:[Ee][+-]?\d+)?)(?:\s+|:)(-?\d+[.,]?\d*(?:[Ee][+-]?\d+)?)").unwrap();
        re.captures_iter(s).map(|c| (c[1].to_string(), c[2].to_string())).collect()
    }

    #[test]
    fn decimal_comma_in_mz() {
        // Previously: no peak read (the comma was only accepted in the intensity), spectrum deleted
        let spec = "FILENAME: a.msp\nName: X\nNum Peaks: 4\n56,0495 20\n69,0447\t15,5\n83,0604  10\n1,100713E2 6e1\n";
        let k: HashMap<String, String> = HashMap::new();
        assert_eq!(parse_msp_spectrum(spec, &k).unwrap().peaks, vec![(56.0495, 20.0), (69.0447, 15.5), (83.0604, 10.0), (110.0713, 60.0)]);
        // Comma followed by a space: separator between two numbers, not a decimal comma. As before: not a peak
        assert!(peaks("85, 999\n").is_empty());
        // A single "m/z,intensity" pair per line, without a space: not read as a comma m/z followed by the next
        // line (that would give bogus peaks). As before: no peak
        assert!(peaks("85,999\n86,23\n").is_empty());
        // Files without a comma in the m/z: same reading as with the old pattern
        for s in ["85 999\n86 23\n", "85\t999\n86\t23", "85:999\n86:23\n", "1.5e2 3,5\n100.5 1,5E+02\n", "85\n86 23\n", "-1.5 2\n", "85 999 86 23\n"] {
            assert_eq!(peaks(s), old_pattern(s), "{s:?}");
        }
    }

    #[test]
    fn nist_format_several_peaks_per_line() {
        let p = peaks("85 999; 86 23; 87 5;\n88 1; 89 2\n");
        assert_eq!(p.len(), 5);
        assert_eq!(p[2], ("87".to_string(), "5".to_string()));
        assert_eq!(p[4], ("89".to_string(), "2".to_string()));
        // annotations in quotes and ":" separator
        let p = peaks("41 47 \"C3H5+\"; 43:100 \"C2H3O+\";\n");
        assert_eq!(p, vec![("41".into(), "47".into()), ("43".into(), "100".into())]);
    }

    #[test]
    fn full_nist_spectrum() {
        // Full NIST MSP block: the metadata / peaks split keeps all the peak lines
        let spec = "FILENAME: nist.msp\nName: Caffeine\nPrecursor_type: [M+H]+\nPrecursorMZ: 195.0877\nNum Peaks: 5\n42 12; 69 30; 110 45;\n138 999; 195 120;\n";
        let caps = crate::globals_vars::METADATA_PEAK_LIST_SPLIT_PATTERN_MSP.captures(spec).unwrap();
        assert!(caps.get(1).unwrap().as_str().contains("Num Peaks: 5"));
        assert_eq!(peaks(caps.get(2).unwrap().as_str()).len(), 5);
    }

    #[test]
    fn other_formats_read_as_before() {
        for s in ["85 999\n86 23\n", "85\t999\n86\t23", "85:999\n86:23\n", "85 999 \"a;b\"\n86 23\n", "85 999;\n86 23\n", "1.5e2 3,5\n"] {
            let before: Vec<(String, String)> = crate::globals_vars::peak_pairs(s)
                .map(|(mz, int)| (mz.to_string(), int.to_string())).collect();
            assert_eq!(peaks(s), before, "{s:?}");
        }
        // Without ";", the string is not even copied
        assert!(matches!(split_nist_peak_lines("85 999\n"), std::borrow::Cow::Borrowed(_)));
    }

    #[test]
    fn parse_decimal_identical_to_old_code() {
        let cases = ["123.4567", "12,5", "1,2,3", "-0.5", "1e-3", "1E+5", "7", "", "abc", "1.", ",5", "  1.0", "NaN", "inf"];
        for s in cases {
            let old = s.replace(",", ".").parse::<f64>().unwrap_or(0.0);
            let new = parse_decimal(s);
            // to_bits: also compares NaNs and the sign of zero
            assert_eq!(old.to_bits(), new.to_bits(), "value {s:?}");
        }
    }
}
