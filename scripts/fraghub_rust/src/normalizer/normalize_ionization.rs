// src/normalizer/normalize_ionization.rs
use std::collections::HashMap;

/// Normalizes the ionization mode by reading IONIZATION, then INSTRUMENTTYPE, then IONMODE.
///
/// For a Python developer: This function illustrates "Pattern Matching" with `if let`.
/// It is a very elegant way of saying "If this contains something, extract it and run this block".
///
/// # Arguments
/// * `metadata_dict` (HashMap<String, String>): The spectrum metadata dictionary.
///
/// # Returns
/// * `HashMap<String, String>`: The dictionary with the standardized ionization.
pub fn normalize_ionization(mut metadata_dict: HashMap<String, String>) -> HashMap<String, String> {
    let mut found_mode: Option<String> = None;

    // Original value kept for the instrument search (next step), which would otherwise only see the
    // rewritten value: GNPS JSON "Ion_Source: LC-ESI" became "ESI", the LC was lost ("ESI-FT" instead
    // of "LC-ESI-FT" as in the GNPS MSP). Internal key INSTRUMENT_HINTS, never written.
    if let Some(raw) = metadata_dict.get("IONIZATION").map(|s| s.trim().to_string()) {
        if !raw.is_empty() {
            let e = metadata_dict.entry(crate::globals_vars::INSTRUMENT_HINTS_KEY.to_string()).or_default();
            if !e.is_empty() { e.push(' '); }
            e.push_str(&raw);
        }
    }

    // 1. Look in IONIZATION first
    // Extract the value. If it does not exist, the block is skipped without raising a KeyError.
    if let Some(ion) = metadata_dict.get("IONIZATION") {
        if let Some(caps) = crate::globals_vars::IONIZATION_MODE_PATTERN.captures(ion) {
            // Regular expression (capture) groups also return Options.
            if let Some(m) = caps.get(1) {
                // Upper-case it to guarantee the correction (e.g. "apci" -> "APCI").
                found_mode = Some(m.as_str().to_uppercase());
            }
        }
    }

    // 2. If nothing was found, look in INSTRUMENTTYPE
    // `.is_none()` is equivalent to `found_mode is None` in Python.
    if found_mode.is_none() {
        if let Some(inst) = metadata_dict.get("INSTRUMENTTYPE") {
            if let Some(caps) = crate::globals_vars::IONIZATION_MODE_PATTERN.captures(inst) {
                if let Some(m) = caps.get(1) {
                    found_mode = Some(m.as_str().to_uppercase());
                }
            }
        }
    }

    // 3. Otherwise, in IONMODE: MoNA sometimes stores the ion source in "ionization mode" ("ESI"), mapped to
    //    IONMODE; the positive / negative mode is then deduced later from the adduct, but the ESI was lost
    if found_mode.is_none() {
        if let Some(mode) = metadata_dict.get("IONMODE") {
            if let Some(caps) = crate::globals_vars::IONIZATION_MODE_PATTERN.captures(mode) {
                if let Some(m) = caps.get(1) {
                    found_mode = Some(m.as_str().to_uppercase());
                }
            }
        }
    }

    // 4. Apply and correct
    // `mut mode` allows modifying the local variable `mode` extracted from `Some()`.
    if let Some(mut mode) = found_mode {
        // Fix the common typo "ACPI" instead of "APCI"
        if mode == "ACPI" {
            mode = "APCI".to_string(); // Must be a String, not a &str
        }
        metadata_dict.insert("IONIZATION".to_string(), mode);
    } else {
        // If there was nothing, make sure the field exists and is empty.
        metadata_dict.insert("IONIZATION".to_string(), String::new());
    }

    metadata_dict
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_ionization_kept_for_the_instrument() {
        // GNPS JSON: "Ion_Source: LC-ESI" -> IONIZATION "ESI", but "LC-ESI" stays visible for the instrument
        let m: HashMap<String, String> = [("IONIZATION".to_string(), "LC-ESI".to_string()),
            (crate::globals_vars::INSTRUMENT_HINTS_KEY.to_string(), "".to_string())].into_iter().collect();
        let m = normalize_ionization(m);
        assert_eq!(m["IONIZATION"], "ESI");
        assert_eq!(m[crate::globals_vars::INSTRUMENT_HINTS_KEY], "LC-ESI");
        // Hints already present: concatenated
        let m: HashMap<String, String> = [("IONIZATION".to_string(), "LC-ESI".to_string()),
            (crate::globals_vars::INSTRUMENT_HINTS_KEY.to_string(), "Triple_Quad".to_string())].into_iter().collect();
        assert_eq!(normalize_ionization(m)[crate::globals_vars::INSTRUMENT_HINTS_KEY], "Triple_Quad LC-ESI");
        // No ionization: no hint added
        let m: HashMap<String, String> = [("INSTRUMENTTYPE".to_string(), "LC-ESI-QTOF".to_string())].into_iter().collect();
        let m = normalize_ionization(m);
        assert_eq!(m["IONIZATION"], "ESI");
        assert!(!m.contains_key(crate::globals_vars::INSTRUMENT_HINTS_KEY));
    }

    #[test]
    fn ionization_read_from_ionization_mode() {
        // MoNA: "ionization mode: ESI" (mapped to IONMODE), no other ionization field
        let m: HashMap<String, String> = [("IONMODE".to_string(), "ESI".to_string())].into_iter().collect();
        assert_eq!(normalize_ionization(m)["IONIZATION"], "ESI");
        // A real ionization mode gives nothing
        let m: HashMap<String, String> = [("IONMODE".to_string(), "Positive".to_string())].into_iter().collect();
        assert_eq!(normalize_ionization(m)["IONIZATION"], "");
        // IONIZATION or INSTRUMENTTYPE keep priority
        let m: HashMap<String, String> = [("IONMODE".to_string(), "ESI".to_string()),
            ("INSTRUMENTTYPE".to_string(), "LC-APCI-QTOF".to_string())].into_iter().collect();
        assert_eq!(normalize_ionization(m)["IONIZATION"], "APCI");
    }
}
