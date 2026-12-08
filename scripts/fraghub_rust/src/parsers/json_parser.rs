// src/parsers/json_parser.rs
use pyo3::prelude::*;
use crate::spectrum::Spectrum;
use rayon::prelude::*;
use std::collections::HashMap;
use crate::parsers::raw_metadata::RawMetadata;
use std::time::Duration;


struct ParsedJsonSpectrum {
    metadata: RawMetadata, // raw fields, in JSON object order
    peaks: Vec<(f64, f64)>,
}

/// Native, very fast parser for JSON peak lists.
///
/// For a Python developer: note the `unsafe` keyword. In Rust, reading memory directly
/// while skipping UTF-8 validation can crash the program if the data 
/// is invalid. Here, `unsafe` is used because the bytes were already checked by hand (via `is_ascii_digit()`) 
/// to be valid. This kind of trick is what makes Rust as fast as C or C++.
///
/// # Arguments
/// * `peak_list_string` (&str) : The peak list as raw text.
///
/// # Returns
/// * `Vec<(f64, f64)>` : The list of `(m/z, intensity)` tuples.
fn parse_json_peak_list_rust(peak_list_string: &str) -> Vec<(f64, f64)> {
    let bytes = peak_list_string.as_bytes();
    let mut numbers = Vec::with_capacity(1024);
    let mut start = None;

    for (i, &b) in bytes.iter().enumerate() {
        let is_num_char = b.is_ascii_digit() || b == b'.' || b == b'-' || b == b'e' || b == b'E' || b == b'+';
        if is_num_char {
            if start.is_none() { start = Some(i); }
        } else if let Some(s) = start {
            // SAFETY: The bytes are guaranteed to be valid ASCII digits/symbols
            let s_val = unsafe { std::str::from_utf8_unchecked(&bytes[s..i]) };
            if let Ok(num) = s_val.parse::<f64>() { numbers.push(num); }
            start = None;
        }
    }
    if let Some(s) = start {
        let s_val = unsafe { std::str::from_utf8_unchecked(&bytes[s..]) };
        if let Ok(num) = s_val.parse::<f64>() { numbers.push(num); }
    }

    let mut peaks = Vec::with_capacity(numbers.len() / 2);
    for chunk in numbers.chunks_exact(2) {
        peaks.push((chunk[0], chunk[1]));
    }
    peaks
}

use crate::loaders::{INJECTED_FILENAME, INJECTED_FILEHASH, INJECTED_PREFIX};

/// Text value without its leading and trailing quote (GNPS: "\"Candidate Trihydroxylated bile
/// acid…\"", MoNA: "\"3,4-DIHYDROXYPHENYLGLYCOL\"") : same rule as the MSP parser
/// (METADATA_STRIP_VALUE_PATTERN). Previously, the same name kept its quotes in JSON but not in MSP.
fn strip_value(s: &str) -> String {
    crate::globals_vars::METADATA_STRIP_VALUE_PATTERN.replace_all(s, "").into_owned()
}

/// Non-empty JSON array of numbers or strings -> "v1, v2, ..."; `None` for any other array or value.
fn scalar_list(val: &serde_json::Value) -> Option<String> {
    let arr = val.as_array()?;
    if arr.is_empty() {
        return None;
    }
    let mut parts = Vec::with_capacity(arr.len());
    for x in arr {
        if let Some(s) = x.as_str() {
            parts.push(s.to_string());
        } else if x.is_number() {
            parts.push(x.to_string());
        } else {
            return None;
        }
    }
    Some(parts.join(", "))
}

/// `"key=value"` field of a MoNA comment written as a list ("\"compound id=MX_C1_210\" \"retention time=2.2957\"").
static QUOTED_SUB_FIELD: once_cell::sync::Lazy<regex::Regex> =
    once_cell::sync::Lazy::new(|| regex::Regex::new(r#""([^"=]+)=([^"]*)""#).unwrap());

/// MoNA comment written as a list of at least two `"key=value"` fields: those fields, as the
/// MSP parser reads them in the Comments field; empty otherwise (free-text comment, kept as is).
/// A "computed ..." name is marked as computed (fallback value), as in MSP.
/// MoNA JSON writes the list without the leading and trailing quote
/// (`computed SMILES=…" "author=…" … "MoNA Rating=4.6`): they are added back before reading.
fn comment_sub_fields(raw: &str) -> Vec<(bool, String, String)> {
    let t = raw.trim();
    let quoted = format!("{}{}{}", if t.starts_with('"') { "" } else { "\"" }, t, if t.ends_with('"') { "" } else { "\"" });
    let found: Vec<(bool, String, String)> = QUOTED_SUB_FIELD.captures_iter(&quoted).filter_map(|c| {
        let key = c[1].trim().to_lowercase();
        let is_computed = crate::globals_vars::COMPUTED_PATTERN.is_match(&key);
        let key = if is_computed { crate::globals_vars::COMPUTED_PATTERN.replace_all(&key, "").trim().to_string() } else { key };
        (!key.is_empty()).then(|| (is_computed, key, c[2].trim().to_string()))
    }).collect();
    if found.len() >= 2 { found } else { Vec::new() }
}

/// Reads a MoNA list [{name, value, computed}]: text or number value. Entries with "computed: true"
/// go into `computed` (fallback values), the others into `metadata`.
/// The name is stripped of surrounding spaces, as in MSP (MoNA writes "analytical method     ": the field
/// was not linked to any key).
/// A comment written as a `"key=value"` list is also read field by field, as in MSP: its fields go
/// into `from_comments`, used only when there is no real field (MoNA JSON: "retention time=2.2957" was only
/// read in MSP).
fn read_mona_metadata(items: &[serde_json::Value], metadata: &mut RawMetadata, computed: &mut Vec<(String, String)>,
                      from_comments: &mut Vec<(bool, String, String)>) {
    for item in items {
        if let Some(name) = item["name"].as_str() {
            let name_lower = name.trim().to_lowercase();
            if let Some(raw) = item["value"].as_str() {
                if crate::globals_vars::COMMENT_PATTERN.is_match(&name_lower) {
                    from_comments.extend(comment_sub_fields(raw));
                }
            }
            let val = if let Some(val) = item["value"].as_str() {
                strip_value(val)
            } else if let Some(val) = item["value"].as_f64() {
                val.to_string()
            } else {
                continue;
            };
            if item["computed"].as_bool() == Some(true) {
                computed.push((name_lower, val));
            } else {
                metadata.insert(name_lower, val);
            }
        }
    }
}

fn parse_json_peak_array(val: &serde_json::Value) -> Vec<(f64, f64)> {
    let mut peaks = Vec::new();
    if let Some(arr) = val.as_array() {
        peaks.reserve(arr.len());
        for item in arr {
            if let Some(pair) = item.as_array() {
                if pair.len() >= 2 {
                    let mz = pair[0].as_f64().unwrap_or(0.0);
                    let int = pair[1].as_f64().unwrap_or(0.0);
                    peaks.push((mz, int));
                }
            }
        }
    }
    peaks
}

/// Parses ONE JSON spectrum (text from the reader, with the file name and hash at the top):
/// raw fields (before renaming) and peaks. `None` if the text is not a readable spectrum.
/// Output of the parallel loop as is, so that it can be tested.
fn parse_json_spectrum(json_str: &str) -> Option<ParsedJsonSpectrum> {
    let v: serde_json::Value = serde_json::from_str(&json_str).ok()?;
    let mut metadata = RawMetadata::with_capacity(32);
    let mut peaks = Vec::new();

    // File name and hash: keys added by the reader (loaders::INJECTED_*). Previously, the
    // reader added "filename" / "filehash": a "filename" key of the file overwrote them.
    let is_mona = v.get("compound").is_some() && v.get("id").is_some() && v.get("metaData").is_some() && v.get("spectrum").is_some() && v.get(INJECTED_FILENAME).is_some();

    if let Some(fh) = v.get(INJECTED_FILEHASH).and_then(|h| h.as_str()) { metadata.insert("filehash".to_string(), fh.to_string()); }
    if let Some(fnm) = v.get(INJECTED_FILENAME).and_then(|f| f.as_str()) { metadata.insert("filename".to_string(), fnm.to_string()); }

    if is_mona {
        if let Some(comp_name) = v["compound"].get(0).and_then(|c| c["names"].get(0)).and_then(|n| n["name"].as_str()) {
            metadata.insert("compound_name".to_string(), strip_value(comp_name));
        } else {
            metadata.insert("compound_name".to_string(), "".to_string());
        }
        // Other names of the compound (which become "Synon:" lines in the MoNA MSP): in silico hints
        // ("$:07 In-Silico-Spectrum", FAHFA spectra without tag or library). Previously, only the first name was read.
        if let Some(names) = v["compound"].get(0).and_then(|c| c["names"].as_array()) {
            let others: Vec<&str> = names.iter().skip(1).filter_map(|n| n["name"].as_str())
                .map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
            if !others.is_empty() {
                metadata.insert("mona_other_names".to_string(), others.join(" ; "));
            }
        }

        // MoNA "computed" values (recomputed by MoNA: SMILES, InChI, formula, masses...):
        // set aside and used only when the original value is missing (see below).
        // Previously, a "computed" SMILES (without stereochemistry) replaced the submitter's one.
        let mut computed: Vec<(String, String)> = Vec::new();
        let mut from_comments: Vec<(bool, String, String)> = Vec::new();

        if let Some(meta) = v["compound"].get(0).and_then(|c| c["metaData"].as_array()) {
            read_mona_metadata(meta, &mut metadata, &mut computed, &mut from_comments);
        }

        // Classification extraction (MoNA uses ClassyFire by default)
        if let Some(classifications) = v["compound"].get(0).and_then(|c| c["classification"].as_array()) {
            for item in classifications {
                if let Some(name) = item["name"].as_str() {
                    let name_lower = format!("classyfire_{}", name.to_lowercase().replace(" ", "_"));
                    if let Some(val) = item["value"].as_str() {
                        metadata.insert(name_lower, strip_value(val));
                    }
                }
            }
        }

        if let Some(id) = v["id"].as_str() { metadata.insert("spectrum_id".to_string(), id.to_string()); }

        if let Some(meta) = v["metaData"].as_array() {
            read_mona_metadata(meta, &mut metadata, &mut computed, &mut from_comments);
        }

        // "In-Silico" tag: predicted spectrum. Without this tag, PREDICTED is not filled (previously: "false"), so
        // that normalize_predicted looks for the other hints as in MSP (instrument type "in-silico QTOF",
        // comments...): a "false" there is taken as a decision of the source and stops the detection.
        let mut tag_texts: Vec<&str> = Vec::new();
        if let Some(tags) = v["tags"].as_array() {
            for tag in tags {
                if let Some(text) = tag["text"].as_str() {
                    if text.trim().eq_ignore_ascii_case("in-silico") {
                        metadata.insert("predicted".to_string(), "true".to_string());
                    }
                    tag_texts.push(text);
                }
            }
        }
        // Tags and library ("LipidBlast 2022", "LipidBlast In-Silico MS/MS Database..."): missing from
        // the MSP export, kept as in silico hints (key_to_convert.csv: mona_tags, mona_library)
        if !tag_texts.is_empty() {
            metadata.insert("mona_tags".to_string(), tag_texts.join(", "));
        }
        let library: Vec<&str> = ["library", "description"].iter()
            .filter_map(|k| v["library"][*k].as_str()).filter(|s| !s.trim().is_empty()).collect();
        if !library.is_empty() {
            metadata.insert("mona_library".to_string(), library.join(" ; "));
        }

        if let Some(splash) = v.get("splash").and_then(|s| s.get("splash")).and_then(|s| s.as_str()) {
            metadata.insert("splash".to_string(), splash.to_string());
        }

        if let Some(spec) = v["spectrum"].as_str() {
            peaks = parse_json_peak_list_rust(spec);
        }

        // Fields read from a list comment, then "computed" values last: only where there is
        // no original value (neither the same field, nor a synonym filled earlier: they come after all the
        // other fields)
        for (is_computed, name, val) in from_comments {
            if is_computed { computed.push((name, val)); } else { metadata.insert_if_absent(name, val); }
        }
        for (name, val) in computed {
            metadata.insert_if_absent(name, val);
        }
    } else {
        let mut matched = false;
        for pk in ["spectrum", "peaks_json", "peaks"] {
            if let Some(pval) = v.get(pk) {
                if let Some(pstr) = pval.as_str() {
                    peaks = parse_json_peak_list_rust(pstr);
                } else {
                    peaks = parse_json_peak_array(pval);
                }
                matched = true;
                break;
            }
        }
        // No peaks field: spectrum kept with an empty list, deleted later with the reason "peaks list
        // is empty" (written to DELETED_SPECTRUMS) instead of being dropped here without a trace
        let _ = matched;

        if let Some(obj) = v.as_object() {
            for (k, val) in obj {
                let k_str = k.as_str();
                if k_str != "spectrum" && k_str != "peaks_json" && k_str != "peaks" && !k_str.starts_with(INJECTED_PREFIX) {
                    if let Some(s) = val.as_str() {
                        metadata.insert(k.to_lowercase(), strip_value(s));
                    } else if val.is_number() || val.is_boolean() {
                        metadata.insert(k.to_lowercase(), val.to_string());
                    } else if let Some(text) = scalar_list(val) {
                        // List of simple values (MSnLib: "collision_energy": [20.0, 30.0, 60.0, 40.0] for
                        // a merged spectrum): kept as the text "20.0, 30.0, 60.0, 40.0". Previously, ignored.
                        metadata.insert(k.to_lowercase(), text);
                    }
                }
            }
        }
        // The collision energy written in the name (GNPS: "… CollisionEnergy:102040") is read for ALL
        // formats, during name normalization (normalizer/normalize_name.rs). Previously: only here, in JSON.
    }

    Some(ParsedJsonSpectrum { metadata, peaks })
}

/// Main JSON parsing function, using Rayon.
///
/// For a Python developer: this is where Python's `multiprocessing` is replaced.
/// `.into_par_iter()` (provided by the Rayon library) instantly turns our for loop
/// into a multi-threaded loop. No need to manage Processes, Queues or to `pickle` the data:
/// Rayon spreads the load over all processor cores without any memory leak.
///
/// # Arguments
/// * `py` (Python) : The PyO3 token used to call the callbacks.
/// * `rust_strings` (Vec<String>) : The JSON spectra as strings.
/// * `keys_dict` (HashMap<String, String>) : The key mapping.
/// * `keys_list` (Vec<String>) : The list of required columns.
/// * `progress_callback` (Option<PyObject>) : Progress callback.
/// * `total_items_callback` (Option<PyObject>) : Total count callback.
/// * `prefix_callback` (Option<PyObject>) : Text prefix callback.
/// * `item_type_callback` (Option<PyObject>) : Item type callback.
///
/// # Returns
/// * `PyResult<Vec<Spectrum>>` : The list of spectra parsed in parallel.
pub fn json_to_dict_processing(
    py: Python,
    mut rust_strings: Vec<String>,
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
    if let Some(cb) = &prefix_callback { let _ = cb.call1(py, ("Parsing JSON spectrums:",)); }
    if let Some(cb) = &item_type_callback { let _ = cb.call1(py, ("spectra",)); }

    let mut result_list = Vec::new();

    let mut processed = 0;
    let chunk_size = 3000;

    // --- RAM SHIELD 2: fast extraction from the end (O(1) move) ---
    while !rust_strings.is_empty() {
        let end = rust_strings.len();
        let start = if end > chunk_size { end - chunk_size } else { 0 };
        let chunk: Vec<String> = rust_strings.drain(start..end).collect();
        let current_chunk_len = chunk.len();

        let parsed_chunk: Vec<ParsedJsonSpectrum> = py.allow_threads(|| {
            chunk.into_par_iter().filter_map(|json_str| parse_json_spectrum(&json_str)).collect()
        });

        for parsed in parsed_chunk {
            let mut spec = Spectrum::default();

            // Renaming to FragHub keys: if two fields give the same key, the first one in the file wins
            parsed.metadata.map_into(&keys_dict, |mapped| keys_list.iter().any(|k| k == mapped), &mut spec.metadata);
            spec.metadata.insert("DATABASE_NAME".to_string(), db_name.clone());

            spec.peaks = parsed.peaks;

            for key in &keys_list {
                if !spec.metadata.contains_key(key) && key != "PEAKS_LIST" {
                    spec.metadata.insert(key.clone(), "".to_string());
                }
            }

            result_list.push(spec);
        }

        processed += current_chunk_len;
        if let Some(cb) = &progress_callback { let _ = cb.call1(py, (processed,)); }

        py.allow_threads(|| { std::thread::sleep(Duration::from_millis(1)); });
    }

    Ok(result_list)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Text as given by the reader: file name and hash added at the start of the object
    fn as_loaded(obj: &str, filename: &str) -> String {
        format!(r#"{{"{}":"{}","{}":"h","#, INJECTED_FILENAME, filename, INJECTED_FILEHASH) + &obj.trim()[1..]
    }

    fn mapped(obj: &str, filename: &str, keys: &[(&str, &str)]) -> HashMap<String, String> {
        let k: HashMap<String, String> = keys.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let parsed = parse_json_spectrum(&as_loaded(obj, filename)).expect("spectrum read");
        let mut out = HashMap::new();
        parsed.metadata.map_into(&k, |_| true, &mut out);
        out
    }

    // Reduced MoNA spectrum (real structure of the MoNA export, values from spectrum WA002994)
    const MONA: &str = r#"{"compound":[{"names":[{"name":"Cefuroxime"}],
        "metaData":[
          {"name":"SMILES","value":"CO/N=C(/C1=CC=CO1)\\C(=O)N","computed":false},
          {"name":"molecular formula","value":"C16H16N4O8S","computed":false},
          {"name":"molecular formula","value":"C16H16N4O8S","computed":true},
          {"name":"total exact mass","value":424.068884472,"computed":true},
          {"name":"SMILES","value":"O=C(O)C1=C(COC(=N)O)","computed":true},
          {"name":"InChI","value":"InChI=1S/C16H16N4O8S/calcule","computed":true}]}],
        "id":"WA002994",
        "metaData":[{"name":"exact mass","value":"424.06888","computed":false},
                    {"name":"spectral entropy","value":4.12,"computed":true}],
        "tags":[{"text":"MassBank"}],
        "spectrum":"100:3.1 101:1.2"}"#;

    #[test]
    fn mona_list_comment_read_field_by_field() {
        // MoNA_0002464: "comments" = "computed SMILES=…\" \"compound id=MX_C1_210\" \"retention time=2.2957\" …
        // \"MoNA Rating=4.6" (no quote at the start or end; read in MSP, not in JSON)
        let keys = [("retention time", "RT"), ("exact mass", "EXACTMASS"), ("spectral entropy", "ENTROPY")];
        let with = |comments: &str| MONA.replace(r#"{"name":"spectral entropy""#,
            &format!(r#"{{"name":"comments","value":{},"computed":false}},{{"name":"spectral entropy""#, serde_json::to_string(comments).unwrap()));
        let out = mapped(&with(r#"computed exact mass=1.0" "compound id=MX_C1_210" "retention time=2.2957"#), "mona.json", &keys);
        assert_eq!(out["RT"], "2.2957");
        // Same list written with all its quotes
        let out = mapped(&with(r#""compound id=MX_C1_210" "retention time=2.2957""#), "mona.json", &keys);
        assert_eq!(out["RT"], "2.2957");
        // A real field comes first (original exact mass), the comment's "computed" value is only a fallback
        assert_eq!(out["EXACTMASS"], "424.06888");
        // Free text or a single field: no splitting
        let out = mapped(&with("acquired with retention time=5 min"), "mona.json", &keys);
        assert!(!out.contains_key("RT"));
        let out = mapped(&with(r#""retention time=2.2957""#), "mona.json", &keys);
        assert!(!out.contains_key("RT"));
    }

    #[test]
    fn mona_original_value_kept_computed_as_fallback() {
        let out = mapped(MONA, "mona.json", &[("smiles", "SMILES"), ("inchi", "INCHI"), ("molecular formula", "FORMULA"),
            ("total exact mass", "EXACTMASS"), ("exact mass", "EXACTMASS"), ("spectral entropy", "ENTROPY"),
            ("spectrum_id", "SPECTRUMID"), ("filename", "FILENAME")]);
        // Submitter's SMILES, not the one recomputed by MoNA
        assert_eq!(out["SMILES"], "CO/N=C(/C1=CC=CO1)\\C(=O)N");
        // No original InChI: MoNA's one is used as fallback
        assert_eq!(out["INCHI"], "InChI=1S/C16H16N4O8S/calcule");
        // Exact mass: the original one ("exact mass") comes before the computed value ("total exact mass")
        assert_eq!(out["EXACTMASS"], "424.06888");
        assert_eq!(out["FORMULA"], "C16H16N4O8S");
        assert_eq!(out["ENTROPY"], "4.12");
        assert_eq!(out["SPECTRUMID"], "WA002994");
        assert_eq!(out["FILENAME"], "mona.json");
        assert_eq!(parse_json_spectrum(&as_loaded(MONA, "mona.json")).unwrap().peaks, vec![(100.0, 3.1), (101.0, 1.2)]);
    }

    #[test]
    fn generic_json_original_file_name() {
        let obj = r#"{"filename":"acquisition.mzML","compound_name":"X","peaks":[[100.0,1.0]]}"#;
        let out = mapped(obj, "entree.json", &[("filename", "FILENAME"), ("filehash", "FILEHASH"), ("compound_name", "NAME")]);
        // File name from the original database; input file kept internally; hash of the input file
        assert_eq!(out["FILENAME"], "acquisition.mzML");
        assert_eq!(out[crate::globals_vars::INPUT_FILENAME_KEY], "entree.json");
        assert_eq!(out["FILEHASH"], "h");
        assert_eq!(out["NAME"], "X");
        // Without an original name: input file name
        let out = mapped(r#"{"compound_name":"X","peaks":[[100.0,1.0]]}"#, "entree.json", &[("filename", "FILENAME")]);
        assert_eq!(out["FILENAME"], "entree.json");
        // Keys added by the reader do not become raw fields
        let parsed = parse_json_spectrum(&as_loaded(obj, "entree.json")).unwrap();
        assert!(parsed.metadata.get(INJECTED_FILENAME).is_none());
    }

    #[test]
    fn quotes_removed_as_in_msp() {
        // GNPS JSON (name in quotes) and MoNA (metaData value in quotes)
        let obj = r#"{"compound_name":"\"Candidate Trihydroxylated bile acid\"","Smiles":"CCO","peaks":[[100.0,1.0]]}"#;
        let out = mapped(obj, "g.json", &[("compound_name", "NAME"), ("smiles", "SMILES")]);
        assert_eq!(out["NAME"], "Candidate Trihydroxylated bile acid");
        assert_eq!(out["SMILES"], "CCO");
        let mona = MONA.replace(r#""name":"Cefuroxime""#, r#""name":"\"Cefuroxime\"""#);
        assert_eq!(mapped(&mona, "m.json", &[("compound_name", "NAME")])["NAME"], "Cefuroxime");
    }

    #[test]
    fn json_energy_list_read_as_text() {
        let obj = r#"{"compound_name":"X","collision_energy":[20.0, 30.0, 60.0, 40.0],"scan_number":[176, 177],"peaks":[[100.0,1.0]],"annotation_history":[{"a":1}]}"#;
        let out = mapped(obj, "msnlib.json", &[("collision_energy", "COLLISIONENERGY"), ("compound_name", "NAME")]);
        assert_eq!(out["COLLISIONENERGY"], "20.0, 30.0, 60.0, 40.0");
        // Single energy: unchanged
        let out = mapped(r#"{"collision_energy":60.0,"peaks":[[100.0,1.0]]}"#, "a.json", &[("collision_energy", "COLLISIONENERGY")]);
        assert_eq!(out["COLLISIONENERGY"], "60.0");
        // List of objects: still ignored
        let parsed = parse_json_spectrum(&as_loaded(obj, "msnlib.json")).unwrap();
        assert!(parsed.metadata.get("annotation_history").is_none());
    }

    #[test]
    fn mona_without_in_silico_tag_detection_as_in_msp() {
        let keys = [("predicted", "PREDICTED"), ("instrument_type", "INSTRUMENTTYPE"), ("filename", "FILENAME")];
        // "In-Silico" tag: predicted
        let tagged = MONA.replace(r#""tags":[{"text":"MassBank"}]"#, r#""tags":[{"text":"In-Silico"}]"#);
        assert_eq!(mapped(&tagged, "mona.json", &keys)["PREDICTED"], "true");
        // Without the tag: PREDICTED left empty, no more "false" that blocked the detection
        let out = mapped(MONA, "mona.json", &keys);
        assert!(out.get("PREDICTED").map_or(true, |p| p.is_empty()));
        // The instrument type "in-silico QTOF" is then recognised, as for the same spectrum in MSP
        let insilico = MONA.replace(r#""metaData":[{"name":"exact mass""#,
            r#""metaData":[{"name":"instrument type","value":"in-silico QTOF","computed":false},{"name":"exact mass""#);
        let keys2 = [("predicted", "PREDICTED"), ("instrument type", "INSTRUMENTTYPE"), ("filename", "FILENAME")];
        let out = mapped(&insilico, "mona.json", &keys2);
        assert_eq!(out["INSTRUMENTTYPE"], "in-silico QTOF");
        assert_eq!(crate::normalizer::normalize_predicted::normalize_predicted(out)["PREDICTED"], "true");
        // Tags, library and origin: gathered in the internal in silico hints key
        let lipidblast = MONA.replace(r#""tags":[{"text":"MassBank"}]"#,
            r#""tags":[{"text":"LipidBlast 2022"}],"library":{"library":"LipidBlast 2022","description":"LipidBlast In-Silico MS/MS Database"}"#)
            .replace(r#""metaData":[{"name":"exact mass""#, r#""metaData":[{"name":"origin","value":"MSDIAL-Neg.msp","computed":false},{"name":"exact mass""#);
        let h = crate::globals_vars::IN_SILICO_HINTS_KEY;
        let keys3 = [("predicted", "PREDICTED"), ("origin", h), ("mona_tags", h), ("mona_library", h), ("filename", "FILENAME")];
        let out = mapped(&lipidblast, "mona.json", &keys3);
        assert_eq!(out[h], "MSDIAL-Neg.msp LipidBlast 2022 LipidBlast 2022 ; LipidBlast In-Silico MS/MS Database");
        assert_eq!(crate::normalizer::normalize_predicted::normalize_predicted(out)["PREDICTED"], "true");
        // Other names of the compound (real case MoNA015815, FAHFA): read like the MSP Synon lines
        let fahfa = MONA.replace(r#""names":[{"name":"Cefuroxime"}]"#,
            r#""names":[{"name":"16-LIAHSA [DMED-FAHFA]"},{"name":"$:00 ms2"},{"name":"$:07 In-Silico-Spectrum"}]"#);
        let keys5 = [("predicted", "PREDICTED"), ("compound_name", "NAME"), ("mona_other_names", h), ("filename", "FILENAME")];
        let out = mapped(&fahfa, "mona.json", &keys5);
        assert_eq!(out["NAME"], "16-LIAHSA [DMED-FAHFA]");
        assert_eq!(out[h], "$:00 ms2 ; $:07 In-Silico-Spectrum");
        assert_eq!(crate::normalizer::normalize_predicted::normalize_predicted(out)["PREDICTED"], "true");
        // Field name with extra spaces (real case MoNA041205): linked to its key, as in MSP
        let qceims = MONA.replace(r#""metaData":[{"name":"exact mass""#,
            r#""metaData":[{"name":"analytical method     ","value":"Theoretical in-silico spectrum (QCEIMS)","computed":false},{"name":"exact mass""#);
        let out = mapped(&qceims, "mona.json", &[("analytical method", "ANALYTICALMETHOD")]);
        assert_eq!(out["ANALYTICALMETHOD"], "Theoretical in-silico spectrum (QCEIMS)");
        // Experimental spectrum without any hint: still "false"
        let out = mapped(MONA, "mona.json", &keys);
        assert_eq!(crate::normalizer::normalize_predicted::normalize_predicted(out)["PREDICTED"], "false");
    }

    #[test]
    fn gnps_json_empty_inchi_aux_no_longer_blocks_inchikey() {
        let obj = r#"{"spectrum_id":"CCMSLIB00000001547","Compound_Name":"3-Des-Microcystein_LR","peaks_json":"[[289.28,8068.0]]",
            "INCHI_AUX":"N/A","InChIKey_smiles":"IYDKWWDUBYWQGF-NNAZGLEUSA-N","InChIKey_inchi":"","Formula_smiles":"C48H72N10O12","Formula_inchi":""}"#;
        let keys = [("inchi_aux", "INCHIKEY"), ("inchikey_smiles", "INCHIKEY"), ("inchikey_inchi", "INCHIKEY"),
            ("formula_smiles", "FORMULA"), ("formula_inchi", "FORMULA"), ("compound_name", "NAME")];
        let out = mapped(obj, "ALL_GNPS.json", &keys);
        assert_eq!(out["INCHIKEY"], "IYDKWWDUBYWQGF-NNAZGLEUSA-N");
        assert_eq!(out["FORMULA"], "C48H72N10O12");
        // INCHI_AUX filled: it keeps priority, as before
        let obj2 = obj.replace(r#""INCHI_AUX":"N/A""#, r#""INCHI_AUX":"CGZKSPLDUIRCIO-RPCRKUJJSA-N""#);
        assert_eq!(mapped(&obj2, "ALL_GNPS.json", &keys)["INCHIKEY"], "CGZKSPLDUIRCIO-RPCRKUJJSA-N");
    }
}

#[cfg(test)]
mod tests_peaks {
    use super::*;

    #[test]
    fn peaks_written_as_text() {
        // GNPS ("peaks_json"): the peaks are a text. Intensity in scientific notation (real GNPS case)
        assert_eq!(parse_json_peak_list_rust("[[100.5,20.0],[150.25,1.5E+05],[200.0,3e-1],[2.5e2,7]]"),
                   vec![(100.5, 20.0), (150.25, 150000.0), (200.0, 0.3), (250.0, 7.0)]);
        // MoNA ("spectrum"): "m/z:intensity" separated by spaces
        assert_eq!(parse_json_peak_list_rust("100:3.1 101.5:1.2e2"), vec![(100.0, 3.1), (101.5, 120.0)]);
        // Lone number at the end: ignored. Empty text or text without numbers: no peak
        assert_eq!(parse_json_peak_list_rust("[[100.5,20.0],[150.25]]"), vec![(100.5, 20.0)]);
        assert!(parse_json_peak_list_rust("").is_empty());
        assert!(parse_json_peak_list_rust("[]").is_empty());
    }

    #[test]
    fn peaks_as_number_array() {
        let v: serde_json::Value = serde_json::from_str("[[100.5, 20], [150.25, 1.5E+05], [200, 3e-1], [300]]").unwrap();
        // Incomplete pair ([300]): ignored
        assert_eq!(parse_json_peak_array(&v), vec![(100.5, 20.0), (150.25, 150000.0), (200.0, 0.3)]);
        assert!(parse_json_peak_array(&serde_json::json!("pas un tableau")).is_empty());
    }

    #[test]
    fn peaks_field_depending_on_source() {
        let peaks = |obj: &str| parse_json_spectrum(obj).expect("spectrum read").peaks;
        // "peaks_json" as text (GNPS), "peaks" as array (MSnLib), "spectrum" as text: same peaks
        assert_eq!(peaks(r#"{"name":"A","peaks_json":"[[100.5,2e1],[150.25,1.0E2]]"}"#), vec![(100.5, 20.0), (150.25, 100.0)]);
        assert_eq!(peaks(r#"{"name":"A","peaks":[[100.5,2e1],[150.25,1.0E2]]}"#), vec![(100.5, 20.0), (150.25, 100.0)]);
        assert_eq!(peaks(r#"{"name":"A","spectrum":"100.5:2e1 150.25:1.0E2"}"#), vec![(100.5, 20.0), (150.25, 100.0)]);
        // Without a peaks field: spectrum kept, empty list (deleted later with the reason "peaks list is empty")
        let p = parse_json_spectrum(r#"{"name":"A"}"#).expect("spectrum read");
        assert!(p.peaks.is_empty());
        // Text that is not JSON: not a spectrum
        assert!(parse_json_spectrum("ligne quelconque").is_none());
    }
}
