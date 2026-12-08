// src/normalizer/normalize_instruments_and_resolution.rs
use std::collections::HashMap;
use regex::Regex;
use once_cell::sync::Lazy;

/// Cleans the basic instrument information.
///
/// For a Python developer: Using `Lazy::new()` compiles the regexes
/// only once, on the first call (equivalent to compiling regexes globally in Python),
/// which avoids killing performance by recompiling them on every pass.
fn apply_common_cleaning(mut s: String) -> String {
    // "q-tof", "it-tof", "qit-tof" -> a single word. (Before: every "-tof" was joined, and in a type
    // "GC-EI-TOF" this gave "eitof": neither the EI ionization nor the TOF analyzer were recognized any more.)
    static ANALYZER_TOF: Lazy<Regex> = Lazy::new(|| Regex::new(r"\b(q|it|qit)[- ]tof").unwrap());
    s = ANALYZER_TOF.replace_all(&s, "${1}tof").into_owned();
    s = s.replace("q-", "q");
    s = s.replace("q exactive", " qexactive ");
    s = s.replace("applied biosystems", " sciex ");
    s = s.replace(" ab ", " sciex ");
    s = s.replace("sciex", " sciex ");

    // TripleTOF (Sciex) is a Q-TOF, not a triple quadrupole (before: classified "qqq")
    static TRIPLE_TOF: Lazy<Regex> = Lazy::new(|| Regex::new(r"triple[- ]?tof").unwrap());
    s = TRIPLE_TOF.replace_all(&s, " qtof ").into_owned();

    static TRIPLE_QUAD: Lazy<Regex> = Lazy::new(|| Regex::new(r"triple[- ]?quad").unwrap());
    s = TRIPLE_QUAD.replace_all(&s, " qqq ").into_owned();

    static UPLC: Lazy<Regex> = Lazy::new(|| Regex::new(r".{3} uplc .{3}").unwrap());
    s = UPLC.replace_all(&s, " ").into_owned();

    s
}

/// Cleans a field: lower case, common cleaning THEN dashes replaced by spaces.
/// (Before, dashes were replaced first: "Q-TOF" became "q tof" and was never recognized.)
fn clean_field(value: &str) -> String {
    apply_common_cleaning(value.to_lowercase()).replace('-', " ")
}

/// Search text: ". words ." (special characters removed, single spaces).
/// "QQ" (MassBank spelling of the triple quadrupole) is searched as "qqq", the tree spelling; the type
/// written in the file is not modified.
fn search_text(parts: &[String]) -> String {
    static CLEAN_CHARS: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^-\w\s]").unwrap());
    let cleaned = CLEAN_CHARS.replace_all(&parts.join(" "), " ").into_owned();
    let words: Vec<&str> = cleaned.split_whitespace().map(|w| if w == "qq" { "qqq" } else { w }).collect();
    format!(". {} .", words.join(" "))
}

/// Text in which the instrument is searched: INSTRUMENT, INSTRUMENTTYPE, IONIZATION and the other fields that
/// describe the instrument (internal key INSTRUMENT_HINTS: MoNA "mass analyzer", "chromatography type"...).
/// Before, only INSTRUMENT and INSTRUMENTTYPE were read: the ion source of GNPS JSON ("LC-ESI", stored in
/// IONIZATION) was not seen, and the same instrument gave "LC-FT" from the JSON and "LC-ESI-FT" from the MSP.
/// COMMENT is used only if all these fields are empty: otherwise, a date ("2020") or the name
/// of the chromatography ("Waters Acquity") could be taken for the model or the brand.
/// In COMMENT, decimal numbers are removed before the search: the computed masses of the MoNA MSP
/// ("computed [M+Cl]-=365.526952788") gave the word "365" (AB SCIEX API 365, hence "LC-QQQ") to spectra
/// with no instrument information at all. Instrument models are integers or words (6530, API 3200).
/// A COMMENT made of a "key=value" "key=value"... list (MoNA MSP) is not read: it has already been split into fields
/// by the MSP reader (real instrument information from it is therefore already in INSTRUMENT, IONIZATION...), and
/// searching the whole text only found random words ("B", "FD", "CE" -> magnetic sector,
/// field desorption, capillary electrophoresis).
fn clean_spectrum_instrument_info(metadata_dict: &HashMap<String, String>) -> String {
    let get = |k: &str| metadata_dict.get(k).map(|s| s.as_str()).unwrap_or("");
    let parts: Vec<String> = ["INSTRUMENT", "INSTRUMENTTYPE", "IONIZATION", crate::globals_vars::INSTRUMENT_HINTS_KEY]
        .iter().map(|k| clean_field(get(k))).collect();
    if parts.iter().all(|p| p.trim().is_empty()) {
        static DECIMAL: Lazy<Regex> = Lazy::new(|| Regex::new(r"[-+]?(?:\d+\.\d+|\d+(?:\.\d+)?[eE][-+]?\d+)").unwrap());
        static QUOTED_FIELD: Lazy<Regex> = Lazy::new(|| Regex::new(r#""[^"=]{1,80}=[^"]*""#).unwrap());
        let comment = get("COMMENT");
        if QUOTED_FIELD.find_iter(comment).take(2).count() >= 2 {
            String::new()
        } else {
            search_text(&[clean_field(&DECIMAL.replace_all(comment, " "))])
        }
    } else {
        search_text(&parts)
    }
}

// Replaces the slow Python regex rf"(\b|^|$){key}(\b|^|$)" with an ultra-fast native check
// Python uses a C-based regex engine, but repeated calls from Python are expensive.
// In Rust, scanning the bytes (`bytes`) directly is vastly faster.
fn is_word_char(b: u8) -> bool { b.is_ascii_alphanumeric() || b == b'_' }

fn contains_word(text: &str, word: &str) -> bool {
    if word.is_empty() { return false; }
    let text_bytes = text.as_bytes(); // Works directly on the ASCII bytes
    let word_bytes = word.as_bytes();
    let word_len = word_bytes.len();

    let mut start = 0;
    while let Some(pos) = text[start..].find(word) {
        let actual_pos = start + pos;
        let end_pos = actual_pos + word_len;

        // Check the word boundaries
        let is_left_boundary = actual_pos == 0 || !is_word_char(text_bytes[actual_pos - 1]);
        let is_right_boundary = end_pos == text_bytes.len() || !is_word_char(text_bytes[end_pos]);

        if is_left_boundary && is_right_boundary { return true; }
        start = actual_pos + 1;
    }
    false
}

/// Walks the hierarchy (JSON configuration tree) to resolve the instrument.
/// The `<'a>` syntax describes a "Lifetime". It tells the compiler that the 
/// references returned by the function live as long as the `tree` passed as parameter.
/// If no key of the level is in the text, the "not found" branch is taken (missing information),
/// as the tree intends. Before, the search stopped: 96.6% of spectra found nothing.
fn search_level<'a>(tree: &'a serde_json::Value, infos: &str) -> Option<(&'a String, &'a serde_json::Value)> {
    let map = tree.as_object()?;
    for (key, next_level) in map {
        if contains_word(infos, key) { return Some((key, next_level)); }
    }
    map.get_key_value(NOT_FOUND)
}

const NOT_FOUND: &str = "not found";

/// Walks down the levels under a node (first key found, otherwise the "not found" branch).
/// Returns the chosen keys and the node reached, or None if a level has neither a matching key nor a "not found" branch.
fn walk<'a>(start: &'a serde_json::Value, infos: &str, levels: usize) -> Option<(Vec<&'a String>, &'a serde_json::Value)> {
    let mut current = start;
    let mut keys = Vec::with_capacity(levels);
    for _ in 0..levels {
        let (key, next) = search_level(current, infos)?;
        keys.push(key);
        current = next;
    }
    Some((keys, current))
}

/// Chooses the brand then walks down the 4 other levels (model, LC/GC, analyzer, ionization).
/// A single brand mentioned: as before, that one. Several brands mentioned (pump, column or chromatograph
/// of another brand: "LC-10ADVPmicro HPLC, Shimadzu; LTQ Orbitrap, Thermo", "QE Focus, Thermo; UPLC I-Class,
/// Waters"): keep the one whose model is found, otherwise the one recognizing the most levels, otherwise the
/// longest model key; on a tie, the first in tree order. Before, the first brand of the tree
/// always won (Shimadzu, Waters) and the instrument stayed unknown.
/// No brand mentioned: the "not found" branch (the model alone can be recognized).
fn search_brand_and_levels<'a>(tree: &'a serde_json::Value, infos: &str) -> Option<(Vec<&'a String>, &'a serde_json::Value)> {
    let map = tree.as_object()?;
    let mut best: Option<((bool, usize, usize), Vec<&String>, &serde_json::Value)> = None;
    let mut brand_cited = false;
    for (brand, node) in map.iter().filter(|(k, _)| k.as_str() != NOT_FOUND && contains_word(infos, k)) {
        brand_cited = true;
        let Some((keys, leaf)) = walk(node, infos, 4) else { continue };
        let score = (keys[0] != NOT_FOUND, keys.iter().filter(|k| k.as_str() != NOT_FOUND).count(), keys[0].len());
        if best.as_ref().map_or(true, |(s, _, _)| score > *s) {
            let mut all = vec![brand];
            all.extend(keys);
            best = Some((score, all, leaf));
        }
    }
    if let Some((_, keys, leaf)) = best { return Some((keys, leaf)); }
    if brand_cited { return None; } // as before: brand found but a dead-end level
    let (brand, node) = map.get_key_value(NOT_FOUND)?;
    let (keys, leaf) = walk(node, infos, 4)?;
    let mut all = vec![brand];
    all.extend(keys);
    Some((all, leaf))
}

/// Elements of an instrument type that the tree must not make disappear.
const TYPE_TOKENS: &[&str] = &[
    "lc", "gc", "ce",
    "esi", "apci", "appi", "ei", "ci", "fab", "fd", "maldi", "ptr",
    "qtof", "qft", "itft", "tof", "toftof", "qqq", "qq", "q", "it", "ittof", "qittof", "qit", "b", "eb", "ebeb", "ft",
];

/// Does the type proposed by the tree contain all the known elements of the type written in the file?
fn keeps_type_tokens(raw_type: &str, new_type: &str) -> bool {
    let tokens = |t: &str| -> Vec<String> {
        clean_field(t).split_whitespace().map(|w| w.to_string()).filter(|w| TYPE_TOKENS.contains(&w.as_str())).collect()
    };
    let new_tokens = tokens(new_type);
    tokens(raw_type).iter().all(|t| new_tokens.contains(t))
}

/// LC/GC/CE/DI missing from the written type. The ionization of the type decides first: ESI -> LC (never GC), EI -> GC
/// (never LC), MALDI / FAB / FD -> DI (sample deposited on a plate, a probe or an emitter: no
/// chromatography; a rare LC-FAB coupling written in the file is kept); otherwise the LC/GC/CE/DI of the
/// tree type (given by the recognized model). E.g. "ESI-QTOF" of a TripleTOF 5600: the tree proposes
/// "LC-ESI-TOF" (refused, it would lose the Q); we keep "ESI-QTOF" + LC.
/// The ionization comes before the tree: the JMS DX-300 has no EI row in the Excel file, the tree proposes LC;
/// "EI-B" must still become "GC-EI-B".
fn add_missing_separation(final_type: &str, tree_type: &str) -> Option<String> {
    let words = |t: &str| -> Vec<String> { clean_field(t).split_whitespace().map(|w| w.to_string()).collect() };
    let is_separation = |w: &str| matches!(w, "lc" | "gc" | "ce" | "di");
    let have = words(final_type);
    if final_type.trim().is_empty() || have.iter().any(|w| is_separation(w)) {
        return None;
    }
    let from_ionization = if have.iter().any(|w| w == "esi") { Some("lc".to_string()) }
        else if have.iter().any(|w| w == "ei") { Some("gc".to_string()) }
        else if have.iter().any(|w| matches!(w.as_str(), "maldi" | "fab" | "fd")) { Some("di".to_string()) }
        else { None };
    let from_tree = || words(tree_type).into_iter().find(|w| is_separation(w));
    let separation = from_ionization.or_else(from_tree)?;
    Some(format!("{}-{}", separation.to_uppercase(), final_type.trim()))
}

/// Was the spectrum acquired by direct injection (without chromatography)? DI word in the type or the ionization,
/// words saying so in the instrument fields ("Flow-injection QqQ/MS", "direct infusion"), or an unambiguous
/// sentence in COMMENT ("The sample was injected by direct infusion."), or a MassIVE dataset
/// (DATASET_ID "MSV…": MSnLib, flow injection).
fn is_direct_injection(metadata_dict: &HashMap<String, String>) -> bool {
    use crate::globals_vars::{DI_TYPE_PATTERN, DIRECT_INJECTION_COMMENT_PATTERN, DIRECT_INJECTION_PATTERN, MASSIVE_DATASET_PATTERN};
    let get = |k: &str| metadata_dict.get(k).map(|s| s.as_str()).unwrap_or("");
    DI_TYPE_PATTERN.is_match(get("INSTRUMENTTYPE")) || DI_TYPE_PATTERN.is_match(get("IONIZATION"))
        || ["INSTRUMENT", "INSTRUMENTTYPE", "IONIZATION", crate::globals_vars::INSTRUMENT_HINTS_KEY]
            .iter().any(|k| DIRECT_INJECTION_PATTERN.is_match(get(k)))
        || DIRECT_INJECTION_COMMENT_PATTERN.is_match(get("COMMENT"))
        || MASSIVE_DATASET_PATTERN.is_match(get(crate::globals_vars::INSTRUMENT_HINTS_KEY))
}

/// Type of a direct-injection spectrum: DI instead of LC ("LC-ESI-QTOF" -> "DI-ESI-QTOF"), or in front
/// ("ESI-QTOF" -> "DI-ESI-QTOF", "Flow-injection QqQ/MS" -> "DI-Flow-injection QqQ/MS").
/// Nothing if the type already says DI, or GC / EI / CE (the GC rule comes first; CE is a separation).
fn with_direct_injection(final_type: &str) -> Option<String> {
    static LC_WORD: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?i)(^|[^A-Za-z0-9])LC([^A-Za-z0-9]|$)").unwrap());
    let words: Vec<String> = clean_field(final_type).split_whitespace().map(|w| w.to_string()).collect();
    if words.iter().any(|w| matches!(w.as_str(), "di" | "gc" | "ei" | "ce")) { return None; }
    let t = final_type.trim();
    if t.is_empty() { return Some("DI".to_string()); }
    if LC_WORD.is_match(t) { return Some(LC_WORD.replace(t, "${1}DI${2}").into_owned()); }
    Some(format!("DI-{}", t))
}

/// A tree value that says nothing ("NOT FOUND") never replaces the file value.
fn is_known(value: &str) -> bool {
    !value.is_empty() && !value.eq_ignore_ascii_case(NOT_FOUND)
}

/// Precisely identifies the instrument model, the ionization type and the resolution.
///
/// # Arguments
/// * `metadata_dict` (HashMap<String, String>): The spectrum metadata dictionary.
/// * `context` (&super::NormalizerContext): Context holding the JSON instrument decision tree.
///
/// # Returns
/// * `HashMap<String, String>`: The dictionary updated with INSTRUMENT, INSTRUMENTTYPE, RESOLUTION.
pub fn normalize_instruments_and_resolution(mut metadata_dict: HashMap<String, String>, context: &super::NormalizerContext) -> HashMap<String, String> {
    let infos = clean_spectrum_instrument_info(&metadata_dict);
    let direct_injection = is_direct_injection(&metadata_dict);
    // Internal key: read only once, here
    metadata_dict.remove(crate::globals_vars::INSTRUMENT_HINTS_KEY);

    // Walk down the 5 levels (Brand, Model, Spectrum Type, Instrument Type, Ionization)
    let Some((keys, current_level)) = search_brand_and_levels(&context.instrument_tree, &infos) else {
        return metadata_dict; // Level without a matching key nor a "not found" branch: dict untouched
    };
    let tree_levels: Vec<String> = keys.into_iter().cloned().collect();

    if tree_levels.len() == 5 {
        metadata_dict.insert("TREE_MARQUE".to_string(), tree_levels[0].clone());
        metadata_dict.insert("TREE_MODELE".to_string(), tree_levels[1].clone());
        metadata_dict.insert("TREE_SPECTYPE".to_string(), tree_levels[2].clone());
        metadata_dict.insert("TREE_INSTYPE".to_string(), tree_levels[3].clone());
        metadata_dict.insert("TREE_IONI".to_string(), tree_levels[4].clone());
    }

    // Level 6: Resolution
    // The tree completes the fields; it never replaces a file value with a less precise one.
    if let Some(res_level) = current_level.as_object() {
        let resolution = if res_level.contains_key("high") { "high" }
        else if res_level.contains_key("low") { "low" }
        else { NOT_FOUND };

        // Safe method chaining via `and_then` to navigate the JSON object.
        if let Some(solution_str) = res_level.get(resolution).and_then(|r| r.get("SOLUTION")).and_then(|s| s.as_str()) {
            let parts: Vec<&str> = solution_str.split(',').map(|p| p.trim()).collect();
            if parts.len() >= 3 {
                let raw_instrument = metadata_dict.get("INSTRUMENT").cloned().unwrap_or_default();
                let raw_type = metadata_dict.get("INSTRUMENTTYPE").cloned().unwrap_or_default();
                let raw_res = metadata_dict.get("RESOLUTION").cloned().unwrap_or_default().to_lowercase();

                // INSTRUMENT: a generic solution ("Agilent instrument") does not replace a written name
                // (e.g. "Pegasus III TOF-MS system, Leco; GC 6890, Agilent" or "Bruker timsTOF Pro 2").
                let generic = parts[0].to_lowercase().ends_with(" instrument");
                if is_known(parts[0]) && (raw_instrument.trim().is_empty() || !generic) {
                    metadata_dict.insert("INSTRUMENT".to_string(), parts[0].to_string());
                }

                // INSTRUMENTTYPE: replaced only if the tree type keeps all the known elements
                // of the written type (LC/GC, ionization, analyzer). Otherwise "LC-ESI-QQ" became "LC-ESI",
                // "GC-EI-TOF" became "GC", "EI-B" lost its EI (used to recognize GC).
                if is_known(parts[1]) && keeps_type_tokens(&raw_type, parts[1]) {
                    metadata_dict.insert("INSTRUMENTTYPE".to_string(), parts[1].to_string());
                }
                // Direct injection: DI (instead of LC); otherwise LC/GC/CE missing from the kept type is added
                // (from the tree, or LC for ESI, GC for EI)
                let kept = metadata_dict.get("INSTRUMENTTYPE").cloned().unwrap_or_default();
                let separated = if direct_injection { with_direct_injection(&kept) }
                    else { add_missing_separation(&kept, if is_known(parts[1]) { parts[1] } else { "" }) };
                if let Some(t) = separated {
                    metadata_dict.insert("INSTRUMENTTYPE".to_string(), t);
                }

                // RESOLUTION: a resolution written as nominal / low is not replaced
                let says_low = raw_res.contains("nominal") || raw_res.contains("low") || raw_res.contains("unit");
                if is_known(parts[2]) && !says_low {
                    metadata_dict.insert("RESOLUTION".to_string(), parts[2].to_string());
                }
            }
        }
    }

    // IONIZATION: the file one if known; otherwise the one of the tree "ionization" level;
    // otherwise the one written in the final type (e.g. "LC-ESI-QTOF" -> ESI).
    // (Before: 2nd piece of the tree type, wrong for two-part types: "ESI-QFT" gave "QFT".)
    let current_ionization = metadata_dict.get("IONIZATION").cloned().unwrap_or_default();
    if current_ionization.trim().is_empty() {
        let from_type = metadata_dict.get("INSTRUMENTTYPE")
            .and_then(|t| crate::globals_vars::IONIZATION_MODE_PATTERN.captures(t))
            .and_then(|c| c.get(1)).map(|m| m.as_str().to_uppercase());
        let ionization = if is_known(&tree_levels[4]) { Some(tree_levels[4].to_uppercase()) } else { from_type };
        if let Some(ion) = ionization {
            metadata_dict.insert("IONIZATION".to_string(), if ion == "ACPI" { "APCI".to_string() } else { ion });
        }
    }

    metadata_dict
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Excerpt of the real tree (datas/instruments_tree.json), same keys and same solutions.
    fn context() -> super::super::NormalizerContext {
        let tree: serde_json::Value = serde_json::from_str(r#"{
          "not found": {
            "orbitrap": {"not found": {"not found": {"not found": {"high": {"SOLUTION": "Thermo Fisher Scientific Orbitrap, LC-FT, HIGH"}}}}},
            "not found": {
              "not found": {"qtof": {"not found": {"high": {"SOLUTION": "NOT FOUND, QTOF, HIGH"}}}},
              "lc": {"qtof": {"esi": {"high": {"SOLUTION": "NOT FOUND, LC-ESI-QTOF, HIGH"}}}}
            }
          },
          "hitachi": {"not found": {"not found": {"b": {"not found": {"low": {"SOLUTION": "Hitachi instrument, B, LOW"}}}}}},
          "thermo": {"qexactive": {"not found": {"qft": {"esi": {"high": {"SOLUTION": "Thermo Fisher Scientific Q-Exactive, ESI-QFT, HIGH"}}}}}},
          "bruker": {"not found": {"not found": {"qtof": {"not found": {"high": {"SOLUTION": "Bruker instrument, QTOF, HIGH"}}}}}}
        }"#).unwrap();
        super::super::NormalizerContext {
            adduct_pos: HashMap::new(), adduct_neg: HashMap::new(),
            adduct_massdiff_pos: HashMap::new(), adduct_massdiff_neg: HashMap::new(),
            instrument_tree: tree,
        }
    }

    fn run(fields: &[(&str, &str)]) -> HashMap<String, String> {
        let m: HashMap<String, String> = fields.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        normalize_instruments_and_resolution(m, &context())
    }

    #[test]
    fn not_found_branch_when_information_missing() {
        // GNPS: "Orbitrap" alone, no brand nor type (before: no match)
        let m = run(&[("INSTRUMENT", "Orbitrap"), ("INSTRUMENTTYPE", "")]);
        assert_eq!(m["INSTRUMENT"], "Thermo Fisher Scientific Orbitrap");
        assert_eq!(m["INSTRUMENTTYPE"], "LC-FT");
        assert_eq!(m["RESOLUTION"], "HIGH");
        // The "NOT FOUND" solution does not replace the file value
        let m = run(&[("INSTRUMENT", ""), ("INSTRUMENTTYPE", "qtof")]);
        assert_eq!(m["INSTRUMENT"], "");
        assert_eq!(m["INSTRUMENTTYPE"], "QTOF");
    }

    #[test]
    fn ionization_and_other_fields_read_for_the_instrument() {
        // GNPS JSON: Instrument "Orbitrap", Ion_Source "LC-ESI" (stored in IONIZATION), no type
        let tree: serde_json::Value = serde_json::from_str(r#"{"not found": {"orbitrap": {"lc": {"not found": {
            "esi": {"high": {"SOLUTION": "Thermo Fisher Scientific Orbitrap, LC-ESI-FT, HIGH"}},
            "not found": {"high": {"SOLUTION": "Thermo Fisher Scientific Orbitrap, LC-FT, HIGH"}}}}}}}"#).unwrap();
        let ctx = super::super::NormalizerContext {
            adduct_pos: HashMap::new(), adduct_neg: HashMap::new(),
            adduct_massdiff_pos: HashMap::new(), adduct_massdiff_neg: HashMap::new(), instrument_tree: tree,
        };
        let run2 = |f: &[(&str, &str)]| normalize_instruments_and_resolution(f.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), &ctx);
        let m = run2(&[("INSTRUMENT", "Orbitrap"), ("INSTRUMENTTYPE", ""), ("IONIZATION", "LC-ESI")]);
        assert_eq!(m["INSTRUMENTTYPE"], "LC-ESI-FT");
        // Hint from another field (internal key), removed afterwards
        let m = run2(&[("INSTRUMENT", "Orbitrap"), ("INSTRUMENT_HINTS", "Liquid Chromatography (LC) ESI")]);
        assert_eq!(m["INSTRUMENTTYPE"], "LC-ESI-FT");
        assert!(!m.contains_key("INSTRUMENT_HINTS"));
    }

    #[test]
    fn q_tof_with_dash_recognized() {
        // MoNA: "Bruker timsTOF Pro 2" / "Q-TOF" (before: "q tof", never recognized)
        let m = run(&[("INSTRUMENT", "Bruker timsTOF Pro 2"), ("INSTRUMENTTYPE", "Q-TOF")]);
        assert_eq!(m["INSTRUMENTTYPE"], "QTOF");
        let m = run(&[("INSTRUMENTTYPE", "LC-ESI-Q-TOF")]);
        assert_eq!(m["INSTRUMENTTYPE"], "LC-ESI-QTOF");
        assert_eq!(m["IONIZATION"], "ESI");
    }

    #[test]
    fn ei_mention_never_erased() {
        // Hitachi "EI-B": the tree solution says "B"; the EI is kept (and GC is added: EI -> GC)
        let m = run(&[("INSTRUMENT", "HITACHI M-80B"), ("INSTRUMENTTYPE", "EI-B")]);
        assert_eq!(m["INSTRUMENTTYPE"], "GC-EI-B");
        assert_eq!(m["INSTRUMENT"], "HITACHI M-80B");
        assert_eq!(m["RESOLUTION"], "LOW");
    }

    #[test]
    fn never_less_precise_than_the_file() {
        // Written type more complete than the tree solution: kept
        assert!(!keeps_type_tokens("LC-ESI-QQ", "LC-ESI"));
        assert!(!keeps_type_tokens("GC-EI-TOF", "GC"));
        assert!(!keeps_type_tokens("LC-ESI-QFT", "LC-ESI-ITFT"));
        assert!(!keeps_type_tokens("EI-B", "GC-B"));
        // Written type without known element, or contained in the solution: replaced
        assert!(keeps_type_tokens("Orbitrap", "LC-FT"));
        assert!(keeps_type_tokens("", "QTOF"));
        assert!(keeps_type_tokens("Q-TOF", "QTOF"));
        assert!(keeps_type_tokens("LC-ESI-MS", "LC-ESI-FT"));
        // Written instrument name: the generic solution does not replace it
        let m = run(&[("INSTRUMENT", "Bruker timsTOF Pro 2"), ("INSTRUMENTTYPE", "Q-TOF")]);
        assert_eq!(m["INSTRUMENT"], "Bruker timsTOF Pro 2");
        // Nominal resolution: kept
        let m = run(&[("INSTRUMENT", "Orbitrap"), ("RESOLUTION", "nominal")]);
        assert_eq!(m["RESOLUTION"], "nominal");
    }

    #[test]
    fn ionization_taken_from_ionization_level() {
        // Before: 2nd piece of the type, "ESI-QFT" gave IONIZATION = "QFT"
        let m = run(&[("INSTRUMENT", "Thermo Q Exactive HF"), ("INSTRUMENTTYPE", "ESI-QFT"), ("IONIZATION", "ESI")]);
        assert_eq!(m["INSTRUMENTTYPE"], "LC-ESI-QFT"); // ESI is always LC
        assert_eq!(m["IONIZATION"], "ESI");
        // File IONIZATION known: never replaced
        let m = run(&[("INSTRUMENT", "Orbitrap"), ("IONIZATION", "APCI")]);
        assert_eq!(m["IONIZATION"], "APCI");
        // Empty IONIZATION: taken from the final type
        let m = run(&[("INSTRUMENTTYPE", "LC-ESI-Q-TOF"), ("IONIZATION", "")]);
        assert_eq!(m["IONIZATION"], "ESI");
    }

    #[test]
    fn comment_only_if_instrument_and_type_empty() {
        let text = clean_spectrum_instrument_info(&[("INSTRUMENT", "Orbitrap"), ("COMMENT", "acquired 2020 on Waters Acquity")]
            .iter().map(|(k, v)| (k.to_string(), v.to_string())).collect());
        assert_eq!(text, ". orbitrap .");
        let text = clean_spectrum_instrument_info(&[("COMMENT", "instrument=Orbitrap")]
            .iter().map(|(k, v)| (k.to_string(), v.to_string())).collect());
        assert_eq!(text, ". instrument orbitrap .");
    }

    #[test]
    fn field_list_comment_not_reread_for_the_instrument() {
        // MoNA MSP: "key=value" list already split into fields; isolated letters no longer give "B" or "FD"
        let comment = r#""SMILES=CC" "isomer=B" "comment=FD 30 CE" "MoNA Rating=3.5""#;
        let m: HashMap<String, String> = [("COMMENT", comment)].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        assert_eq!(clean_spectrum_instrument_info(&m), "");
        // Free-text comment: still read
        let m: HashMap<String, String> = [("COMMENT", "measured on a Q Exactive, ESI positive")].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let text = clean_spectrum_instrument_info(&m);
        assert!(contains_word(&text, "qexactive") && contains_word(&text, "esi"), "{text}");
    }

    #[test]
    fn mona_comment_masses_not_taken_for_a_model() {
        // Real excerpt of the MoNA MSP (1001249): no instrument information, but computed masses
        // (without quotes here: as a "key=value" list, the comment is no longer read at all)
        let comment = r#"computed [M+Cl]-=365.526952788; computed [2M+H]+=2000.0123; computed mass error=-5.040000132794376E-7; MoNA Rating=3.333333333333333; origin=natural_products_neg.msp"#;
        let text = clean_spectrum_instrument_info(&[("COMMENT", comment)].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect());
        assert!(!contains_word(&text, "365"), "{text}");
        assert!(!contains_word(&text, "2000"), "{text}");
        assert!(!contains_word(&text, "333333333333333"), "{text}");
        // A model written in full in the comment stays visible
        let text = clean_spectrum_instrument_info(&[("COMMENT", "instrument=API 3200; rating=4.5")]
            .iter().map(|(k, v)| (k.to_string(), v.to_string())).collect());
        assert!(contains_word(&text, "3200") && contains_word(&text, "api"), "{text}");
    }

    #[test]
    fn several_brands_mentioned_the_one_whose_model_is_found() {
        let tree: serde_json::Value = serde_json::from_str(r#"{
          "not found": {"not found": {"lc": {"not found": {"esi": {"not found": {"SOLUTION": "NOT FOUND, LC-ESI, NOT FOUND"}}}}}},
          "shimadzu": {"not found": {"lc": {"not found": {"esi": {"not found": {"SOLUTION": "Shimadzu instrument, LC-ESI, NOT FOUND"}}}}}},
          "waters": {"not found": {"lc": {"not found": {"esi": {"not found": {"SOLUTION": "Waters instrument, LC-ESI, NOT FOUND"}}}}}},
          "thermo": {
            "ltq orbitrap": {"lc": {"itft": {"esi": {"high": {"SOLUTION": "Thermo Fisher Scientific LTQ Orbitrap, LC-ESI-ITFT, HIGH"}}}}},
            "not found": {"lc": {"qft": {"esi": {"high": {"SOLUTION": "Thermo Fisher Scientific instrument, LC-ESI-QFT, HIGH"}}},
                                 "not found": {"esi": {"not found": {"SOLUTION": "Thermo Fisher Scientific instrument, LC-ESI, NOT FOUND"}}}}}
          }
        }"#).unwrap();
        let ctx = super::super::NormalizerContext {
            adduct_pos: HashMap::new(), adduct_neg: HashMap::new(),
            adduct_massdiff_pos: HashMap::new(), adduct_massdiff_neg: HashMap::new(), instrument_tree: tree,
        };
        let run2 = |f: &[(&str, &str)]| normalize_instruments_and_resolution(f.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), &ctx);
        // Shimadzu pump + Thermo spectrometer: the model is a Thermo one
        let m = run2(&[("INSTRUMENT", "LC-10ADVPmicro HPLC, Shimadzu; LTQ Orbitrap, Thermo Scientific"), ("INSTRUMENTTYPE", "LC-ESI-ITFT")]);
        assert_eq!(m["TREE_MARQUE"], "thermo");
        assert_eq!(m["RESOLUTION"], "HIGH");
        // Model unknown everywhere: the brand recognizing the most levels (Thermo knows QFT, Waters does not)
        let m = run2(&[("INSTRUMENT", "QE Focus, Thermo Scientfic; UPLC I-Class, Waters"), ("INSTRUMENTTYPE", "LC-ESI-QFT")]);
        assert_eq!(m["TREE_MARQUE"], "thermo");
        assert_eq!(m["RESOLUTION"], "HIGH");
        // A single brand: unchanged
        let m = run2(&[("INSTRUMENT", "Waters Xevo"), ("INSTRUMENTTYPE", "LC-ESI")]);
        assert_eq!(m["TREE_MARQUE"], "waters");
        // No brand: "not found" branch
        let m = run2(&[("INSTRUMENTTYPE", "LC-ESI")]);
        assert_eq!(m["TREE_MARQUE"], "not found");
    }

    #[test]
    fn lc_added_when_kept_type_has_no_separation() {
        // From the tree: the tree type is refused (loses the Q) but its LC is taken
        assert_eq!(add_missing_separation("ESI-QTOF", "LC-ESI-TOF").as_deref(), Some("LC-ESI-QTOF"));
        assert_eq!(add_missing_separation("EI-B", "GC-EI-B").as_deref(), Some("GC-EI-B"));
        // Without tree information: ESI is always LC
        assert_eq!(add_missing_separation("ESI-QFT", "").as_deref(), Some("LC-ESI-QFT"));
        // Nothing to add or nothing certain
        assert_eq!(add_missing_separation("LC-ESI-QTOF", "GC-EI-TOF"), None);
        assert_eq!(add_missing_separation("CE-ESI-TOF", ""), None);
        assert_eq!(add_missing_separation("APCI-QTOF", ""), None); // APCI exists in LC and in GC
        // The ionization comes before the tree: EI always GC, even if the tree says LC (JMS DX-300)
        assert_eq!(add_missing_separation("EI-B", "LC-B").as_deref(), Some("GC-EI-B"));
        assert_eq!(add_missing_separation("EI-B", "").as_deref(), Some("GC-EI-B"));
        assert_eq!(add_missing_separation("ESI-QTOF", "GC-QTOF").as_deref(), Some("LC-ESI-QTOF"));
        // FAB and FD: direct introduction, DI even if the tree proposes something else or nothing
        assert_eq!(add_missing_separation("FAB-B", "LC-FAB-B").as_deref(), Some("DI-FAB-B"));
        assert_eq!(add_missing_separation("FAB-EBEB", "").as_deref(), Some("DI-FAB-EBEB"));
        assert_eq!(add_missing_separation("FD-B", "").as_deref(), Some("DI-FD-B"));
        assert_eq!(add_missing_separation("LC-FAB-EBEB", ""), None); // coupling written in the file: kept
        // Ionization saying nothing certain: the tree, otherwise nothing
        assert_eq!(add_missing_separation("CI-B", "GC-CI-B").as_deref(), Some("GC-CI-B"));
        assert_eq!(add_missing_separation("CI-B", "").as_deref(), None);
        assert_eq!(add_missing_separation("", "LC-ESI-QTOF"), None);
        // MALDI: no chromatography, filed as DI even without a recognized model; a type already DI is not touched
        assert_eq!(add_missing_separation("MALDI-TOF", "").as_deref(), Some("DI-MALDI-TOF"));
        assert_eq!(add_missing_separation("MALDI-TOFTOF", "MALDI").as_deref(), Some("DI-MALDI-TOFTOF"));
        assert_eq!(add_missing_separation("DI-MALDI-TOF", "LC-TOF"), None);
        assert_eq!(add_missing_separation("LC-MALDI-TOF", ""), None); // written in the file: kept
        // the tree DI (model without chromatography) completes like LC or GC
        assert_eq!(add_missing_separation("PTR-QTOF", "DI-PTR-TOF").as_deref(), Some("DI-PTR-QTOF"));
        // the TOFTOF analyzer is not erased by a tree type lacking it
        assert!(!keeps_type_tokens("MALDI-TOFTOF", "MALDI"));
        assert!(keeps_type_tokens("MALDI-TOF", "DI-MALDI-TOF"));
    }

    #[test]
    fn direct_injection_as_di() {
        assert_eq!(with_direct_injection("LC-ESI-QTOF").as_deref(), Some("DI-ESI-QTOF"));
        assert_eq!(with_direct_injection("ESI-QTOF").as_deref(), Some("DI-ESI-QTOF"));
        assert_eq!(with_direct_injection("").as_deref(), Some("DI"));
        assert_eq!(with_direct_injection("DI-ESI-qTof"), None);
        assert_eq!(with_direct_injection("GC-EI-TOF"), None);
        assert_eq!(with_direct_injection("EI-B"), None);
        assert_eq!(with_direct_injection("CE-ESI-TOF"), None);
        // Detection: type, instrument fields, comment sentence; nothing otherwise
        let m = |f: &[(&str, &str)]| f.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<HashMap<_, _>>();
        assert!(is_direct_injection(&m(&[("INSTRUMENTTYPE", "DI-ESI-qTof")])));
        assert!(is_direct_injection(&m(&[("INSTRUMENT", "Flow-injection QqQ/MS")])));
        assert!(is_direct_injection(&m(&[("COMMENT", "origin=MassBank; The sample was injected by direct infusion.")])));
        assert!(!is_direct_injection(&m(&[("INSTRUMENTTYPE", "LC-ESI-QTOF"), ("COMMENT", "infusion study")])));
        // MSnLib: MassIVE dataset (DATASET_ID), but not a MassIVE dataset mentioned in COMMENT (MassBank, LC)
        assert!(is_direct_injection(&m(&[(crate::globals_vars::INSTRUMENT_HINTS_KEY, "MSV000094528")])));
        assert!(!is_direct_injection(&m(&[("COMMENT", "DATASET MSV000091754")])));
        // End to end: file LC replaced by DI when the comment says direct injection
        let r = run(&[("INSTRUMENT", "X500R QTOF (AB Sciex LLC, MA, USA)"), ("INSTRUMENTTYPE", "ESI-QTOF"),
                      ("COMMENT", "The sample was injected by direct infusion.")]);
        assert!(r["INSTRUMENTTYPE"].starts_with("DI-"), "{}", r["INSTRUMENTTYPE"]);
        let r = run(&[("INSTRUMENT", "X500R QTOF"), ("INSTRUMENTTYPE", "ESI-QTOF")]);
        assert!(r["INSTRUMENTTYPE"].starts_with("LC-"), "{}", r["INSTRUMENTTYPE"]);
        let r = run(&[("INSTRUMENT", "X500R QTOF"), ("INSTRUMENTTYPE", "ESI-QTOF"),
                      (crate::globals_vars::INSTRUMENT_HINTS_KEY, "MSV000094528")]);
        assert!(r["INSTRUMENTTYPE"].starts_with("DI-"), "{}", r["INSTRUMENTTYPE"]);
    }

    #[test]
    fn qq_searched_as_qqq() {
        assert_eq!(search_text(&[clean_field("LC-ESI-QQ")]), ". lc esi qqq .");
        assert_eq!(search_text(&[clean_field("Xevo TQ")]), ". xevo tq ."); // only the word QQ changes
    }

    #[test]
    fn tripletof_is_a_qtof() {
        assert!(clean_field("TripleTOF 6600").contains("qtof"));
        assert!(clean_field("Triple Quad 5500").contains("qqq"));
        assert_eq!(clean_field("GC-EI-TOF"), "gc ei tof");
        assert_eq!(clean_field("LC-ESI-Q-TOF"), "lc esi qtof");
        assert_eq!(clean_field("LC-ESI-IT-TOF"), "lc esi ittof");
    }
}

