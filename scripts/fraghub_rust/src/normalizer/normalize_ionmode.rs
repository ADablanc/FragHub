// src/normalizer/normalize_ionmode.rs
use std::collections::HashMap;

/// Ionization mode read from the text: "positive", "negative", or `None` if the text says nothing.
///
/// Original rule: the text starts with p / pos / + (positive) or n / neg / - (negative).
/// In addition: surrounding spaces are removed (GNPS: " Positive"), and if the start says nothing, we look for
/// the word positive / negative elsewhere in the text (MoNA comments: "ionmode=ESI Positive").
/// (Empty values such as "N/A" or "unknown" have already been emptied by normalize_empties.)
pub fn ion_mode_from_text(raw: &str) -> Option<&'static str> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    if crate::globals_vars::IONMODE_POS_PATTERN.is_match(t) {
        return Some("positive");
    }
    if crate::globals_vars::IONMODE_NEG_PATTERN.is_match(t) {
        return Some("negative");
    }
    let pos = crate::globals_vars::IONMODE_POS_WORD_PATTERN.is_match(t);
    let neg = crate::globals_vars::IONMODE_NEG_WORD_PATTERN.is_match(t);
    match (pos, neg) {
        (true, false) => Some("positive"),
        (false, true) => Some("negative"),
        _ => None, // neither, or both at once: unreadable
    }
}

/// Ionization mode deduced from the charge written after the last "]" of the adduct:
/// "[M+H]+" or "[M+2H]2+" -> positive, "[M-H]-" -> negative. `None` without bracket, without sign, or with mixed signs.
pub fn ion_mode_from_adduct(adduct: &str) -> Option<&'static str> {
    let t = adduct.trim();
    let close = t.rfind(']')?;
    let signs: String = t[close + 1..].chars().filter(|c| *c == '+' || *c == '-').collect();
    if signs.is_empty() {
        None
    } else if signs.chars().all(|c| c == '+') {
        Some("positive")
    } else if signs.chars().all(|c| c == '-') {
        Some("negative")
    } else {
        None
    }
}

/// Standardizes the IONMODE field to "positive" or "negative".
/// An unreadable text is left as is (the mode may be deduced from the adduct, see below).
///
/// # Arguments
/// * `metadata_dict` (HashMap<String, String>): The spectrum metadata dictionary.
///
/// # Returns
/// * `HashMap<String, String>`: The dictionary with standardized IONMODE.
pub fn normalize_ion_mode(mut metadata_dict: HashMap<String, String>) -> HashMap<String, String> {
    if let Some(mode) = metadata_dict.get("IONMODE").and_then(|m| ion_mode_from_text(m)) {
        metadata_dict.insert("IONMODE".to_string(), mode.to_string());
    }
    metadata_dict
}

/// Missing or unreadable ionization mode: deduce it from the sign of the adduct (already normalized).
/// Before, these spectra reached the splitter without a mode and vanished there without a trace.
/// GC spectrum without a usable adduct: positive (electron ionization gives positive ions), EXCEPT in
/// negative chemical ionization (`negative_ci`, rare case: NCI / ECNI, negative ions), where we do not guess.
/// Otherwise IONMODE stays as is and check_for_bad_adduct deletes the spectrum (with a reason).
pub fn ion_mode_from_adduct_if_missing(mut metadata_dict: HashMap<String, String>, negative_ci: bool) -> HashMap<String, String> {
    let known = matches!(metadata_dict.get("IONMODE").map(|s| s.as_str()), Some("positive") | Some("negative"));
    if !known {
        let from_adduct = metadata_dict.get("PRECURSORTYPE").and_then(|a| ion_mode_from_adduct(a));
        let mode = from_adduct.or_else(|| {
            let filename = crate::globals_vars::input_filename(&metadata_dict);
            let instrument_type = metadata_dict.get("INSTRUMENTTYPE").map(|s| s.as_str()).unwrap_or("");
            (crate::globals_vars::is_gc_spectrum(filename, instrument_type) && !negative_ci).then_some("positive")
        });
        if let Some(mode) = mode {
            metadata_dict.insert("IONMODE".to_string(), mode.to_string());
        }
    }
    metadata_dict
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(fields: &[(&str, &str)]) -> HashMap<String, String> {
        fields.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn mode_read_from_the_text() {
        // Original rule, unchanged
        assert_eq!(ion_mode_from_text("Positive"), Some("positive"));
        assert_eq!(ion_mode_from_text("P"), Some("positive"));
        assert_eq!(ion_mode_from_text("+"), Some("positive"));
        assert_eq!(ion_mode_from_text("Positive-40eV"), Some("positive"));
        assert_eq!(ion_mode_from_text("negative"), Some("negative"));
        assert_eq!(ion_mode_from_text("N"), Some("negative"));
        assert_eq!(ion_mode_from_text("-"), Some("negative"));
        // New cases: leading space (GNPS), word elsewhere in the text (MoNA)
        assert_eq!(ion_mode_from_text(" Positive"), Some("positive"));
        assert_eq!(ion_mode_from_text(" Negative"), Some("negative"));
        assert_eq!(ion_mode_from_text("ESI Positive"), Some("positive"));
        assert_eq!(ion_mode_from_text("ESI Negative"), Some("negative"));
        // Unreadable
        assert_eq!(ion_mode_from_text(""), None);
        assert_eq!(ion_mode_from_text("E"), None);
        assert_eq!(ion_mode_from_text("ESI positive/negative"), None);
    }

    #[test]
    fn mode_deduced_from_the_adduct() {
        assert_eq!(ion_mode_from_adduct("[M+H]+"), Some("positive"));
        assert_eq!(ion_mode_from_adduct("[M+2H]2+"), Some("positive"));
        assert_eq!(ion_mode_from_adduct("[M]+*"), Some("positive"));
        assert_eq!(ion_mode_from_adduct("[M-H]-"), Some("negative"));
        assert_eq!(ion_mode_from_adduct("[M-2H]2-"), Some("negative"));
        assert_eq!(ion_mode_from_adduct("[(M+CH3COOH)-H]-"), Some("negative"));
        assert_eq!(ion_mode_from_adduct("M+H"), None); // without brackets: we do not guess
        assert_eq!(ion_mode_from_adduct("[M+H]"), None);
        assert_eq!(ion_mode_from_adduct(""), None);
    }

    #[test]
    fn deduction_only_if_mode_missing() {
        let m = ion_mode_from_adduct_if_missing(with(&[("IONMODE", ""), ("PRECURSORTYPE", "[M+H]+")]), false);
        assert_eq!(m["IONMODE"], "positive");
        let m = ion_mode_from_adduct_if_missing(with(&[("PRECURSORTYPE", "[M-H]-")]), false);
        assert_eq!(m["IONMODE"], "negative");
        let m = ion_mode_from_adduct_if_missing(with(&[("IONMODE", "E"), ("PRECURSORTYPE", "[M+H]+")]), false);
        assert_eq!(m["IONMODE"], "positive");
        // Mode already known: never replaced (any inconsistency is handled by check_for_bad_adduct)
        let m = ion_mode_from_adduct_if_missing(with(&[("IONMODE", "negative"), ("PRECURSORTYPE", "[M+H]+")]), false);
        assert_eq!(m["IONMODE"], "negative");
        // No usable adduct: unchanged
        let m = ion_mode_from_adduct_if_missing(with(&[("IONMODE", ""), ("PRECURSORTYPE", "")]), false);
        assert_eq!(m["IONMODE"], "");
        // GC spectrum without mode nor adduct: positive by default
        let m = ion_mode_from_adduct_if_missing(with(&[("IONMODE", ""), ("PRECURSORTYPE", ""), ("INSTRUMENTTYPE", "GC-EI-TOF")]), false);
        assert_eq!(m["IONMODE"], "positive");
        // GC spectrum whose adduct says negative: negative
        let m = ion_mode_from_adduct_if_missing(with(&[("IONMODE", ""), ("PRECURSORTYPE", "[M-H]-"), ("INSTRUMENTTYPE", "GC-APCI-QTOF")]), false);
        assert_eq!(m["IONMODE"], "negative");
        // GC spectrum in negative chemical ionization, without mode nor adduct: we do not guess
        let m = ion_mode_from_adduct_if_missing(with(&[("IONMODE", ""), ("PRECURSORTYPE", ""), ("INSTRUMENTTYPE", "GC-EI-TOF")]), true);
        assert_eq!(m["IONMODE"], "");
    }

    #[test]
    fn negative_chemical_ionization_recognized() {
        for t in ["NCI", "GC-NCI-Q", "ECNI", "NICI", "negative chemical ionization", "Negative-Ion Chemical Ionization",
                  "electron capture negative ionization"] {
            assert!(crate::globals_vars::NEGATIVE_CI_PATTERN.is_match(t), "{t}");
        }
        for t in ["EI", "CI", "PCI", "GC-EI-TOF", "positive chemical ionization", "ESI negative"] {
            assert!(!crate::globals_vars::NEGATIVE_CI_PATTERN.is_match(t), "{t}");
        }
    }
}
