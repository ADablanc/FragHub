// src/normalizer/normalize_adduct.rs
use std::collections::HashMap;


/// Standardizes the order of the elements of an adduct after the M part
/// For example: 2M-2H+Ca-H becomes 2M+Ca-2H-H (sorted deterministically)
pub fn standardize_adduct_key(adduct: &str) -> String {
    let first_sign_idx = adduct.find(|c| c == '+' || c == '-');
    match first_sign_idx {
        Some(idx) => {
            let (base, rest) = adduct.split_at(idx);
            let mut parts: Vec<String> = Vec::new();
            let mut current_part = String::new();
            for c in rest.chars() {
                if c == '+' || c == '-' {
                    if !current_part.is_empty() {
                        parts.push(current_part.clone());
                    }
                    current_part.clear();
                }
                current_part.push(c);
            }
            if !current_part.is_empty() {
                parts.push(current_part);
            }
            parts.sort_unstable();
            format!("{}{}", base, parts.join(""))
        }
        None => adduct.to_string(),
    }
}

/// Normalizes the form of the adduct (e.g. "[M+H]+" instead of "M+H").
///
/// For a Python developer: Note how the `NormalizerContext` is passed by reference (`&super::NormalizerContext`).
/// This lets the function look up the large in-RAM adduct dictionaries without copying them.
///
/// # Arguments
/// * `metadata_dict` (HashMap<String, String>): Dictionary containing the metadata.
/// * `context` (&super::NormalizerContext): Global context used to check the validity of the adduct.
///
/// # Returns
/// * `HashMap<String, String>`: The dictionary with the standardized adduct.
pub fn normalize_adduct(mut metadata_dict: HashMap<String, String>, context: &super::NormalizerContext) -> HashMap<String, String> {
    let filename = crate::globals_vars::input_filename(&metadata_dict);
    let inst_type = metadata_dict.get("INSTRUMENTTYPE").map(|s| s.as_str()).unwrap_or("");
    if crate::globals_vars::is_gc_spectrum(filename, inst_type) {
        return metadata_dict; // GC spectra are skipped
    }

    // `.cloned()` extracts a copy of the value so it can be modified freely.
    if let Some(adduct) = metadata_dict.get("PRECURSORTYPE").cloned() {
        let cleaned = clean_adduct(&adduct);
        let standard_key = standardize_adduct_key(&cleaned);

        // Look up the context with the standardized key
        if let Some(canonical) = context.adduct_pos.get(&standard_key) {
            metadata_dict.insert("PRECURSORTYPE".to_string(), canonical.clone());
        } else if let Some(canonical) = context.adduct_neg.get(&standard_key) {
            metadata_dict.insert("PRECURSORTYPE".to_string(), canonical.clone());
        } else {
            // Adduct missing from the tables: keep it in the standard form "[...]charge".
            // Before, the cleaned text was kept as is: "[M+HCOOH-H]-" became "M+HCOOH-H".
            let ion_mode = metadata_dict.get("IONMODE").cloned().unwrap_or_default();
            metadata_dict.insert("PRECURSORTYPE".to_string(), unknown_adduct_form(&adduct, &cleaned, &ion_mode));
        }
    }

    metadata_dict
}

/// Adduct without brackets, parentheses or final charge (e.g. "[M+H]+" -> "M+H", "(M+Na)" -> "M+Na").
/// A sign attached to the M ("M+", "2M-") is kept: it is the molecular ion.
fn clean_adduct(adduct: &str) -> String {
    // `.replace_all` returns a `Cow` (Copy on Write), `.into_owned()` turns it into a mutable `String`.
    let mut cleaned = crate::globals_vars::SUB_ADDUCT_PATTERN.replace_all(adduct, "").into_owned();
    // Replacement for sub_sign_end_adduct_pattern: r"(?<!M)(\-|\+)$"
    if (cleaned.ends_with('+') || cleaned.ends_with('-')) && !cleaned.ends_with("M+") && !cleaned.ends_with("M-") {
        cleaned.pop(); // Removes the last character of the string very efficiently.
    }
    cleaned
}

/// True if the text is an adduct of the tables (adduct_to_convert.csv), however it is written.
fn is_known_adduct(text: &str, context: &super::NormalizerContext) -> bool {
    let key = standardize_adduct_key(&clean_adduct(text));
    context.adduct_pos.contains_key(&key) || context.adduct_neg.contains_key(&key)
        // Or written as a complete adduct, in brackets with its charge ("[M]-", "[M+HCOOH-H]-"):
        // an ordinary name word never has this form. The same adduct in the adduct field is kept
        // (normalize_adduct, standard form): without this, the GNPS MGF ("dapsone [M]-") lost the adduct that
        // JSON and MSP keep.
        || BRACKETED_ADDUCT.is_match(text.trim())
}

static BRACKETED_ADDUCT: once_cell::sync::Lazy<regex::Regex> =
    once_cell::sync::Lazy::new(|| regex::Regex::new(r"^\[\d*M[^\]\s]*\]\d*[+-]$").unwrap());

/// Adduct written at the end of the name when the adduct field is empty.
///
/// Case of the GNPS MGF: no adduct field, the name ends with the adduct ("Hectochlorin M+Na",
/// "Cyclomarin A M+H-H2O"). Applies to any file doing the same. The last word of the name is taken
/// as the adduct only if it has the form of one (an M followed by a sign) AND it is in the adduct
/// tables: an ordinary name is never cut. The adduct is then removed from the name ("Hectochlorin"),
/// as in the GNPS JSON and MSP exports. An adduct already filled in is never replaced, and
/// GC spectra (without adduct) are not touched. The adduct found then goes through the same checks
/// as the others (normalization, ionization mode, consistency with the precursor m/z).
pub fn adduct_from_name_if_missing(mut metadata_dict: HashMap<String, String>, context: &super::NormalizerContext) -> HashMap<String, String> {
    if !metadata_dict.get("PRECURSORTYPE").map_or(true, |a| a.trim().is_empty()) {
        return metadata_dict;
    }
    let filename = crate::globals_vars::input_filename(&metadata_dict);
    let inst_type = metadata_dict.get("INSTRUMENTTYPE").map(|s| s.as_str()).unwrap_or("");
    if crate::globals_vars::is_gc_spectrum(filename, inst_type) {
        return metadata_dict;
    }
    let name = match metadata_dict.get("NAME") {
        Some(n) => n.trim_end().to_string(),
        None => return metadata_dict,
    };
    let Some(cut) = name.rfind(char::is_whitespace) else { return metadata_dict };
    let (head, last) = (name[..cut].trim_end(), &name[cut..].trim());
    if head.is_empty() || !crate::globals_vars::IS_ADDUCT_PATTERN.is_match(last) || !is_known_adduct(last, context) {
        return metadata_dict;
    }
    metadata_dict.insert("PRECURSORTYPE".to_string(), last.to_string());
    metadata_dict.insert("NAME".to_string(), head.to_string());
    metadata_dict
}

/// Adduct written after the structure, in SMILES, INCHI or INCHIKEY ("InChI=1S/... [M-H]-", GNPS INCHI_AUX):
/// removed from the field, so that the structure stays readable, and returned. It is used only if the adduct was found
/// nowhere else (adduct field, end of the name): see values_normalizer, step 8.
/// Only a known adduct (FragHub tables), separated from the structure by a space.
pub fn adduct_from_structure_fields(mut metadata_dict: HashMap<String, String>, context: &super::NormalizerContext) -> (HashMap<String, String>, Option<String>) {
    let mut found: Option<String> = None;
    for key in ["INCHI", "SMILES", "INCHIKEY"] {
        let Some(v) = metadata_dict.get(key) else { continue };
        let v = v.trim().trim_matches('"').trim();
        let Some(cut) = v.rfind(char::is_whitespace) else { continue };
        let (head, last) = (v[..cut].trim_end(), v[cut..].trim());
        if head.is_empty() || !crate::globals_vars::IS_ADDUCT_PATTERN.is_match(last) || !is_known_adduct(last, context) {
            continue;
        }
        if found.is_none() {
            found = Some(last.to_string());
        }
        let head = head.to_string();
        metadata_dict.insert(key.to_string(), head);
    }
    (metadata_dict, found)
}

/// Written form of an adduct missing from the tables: "[" + cleaned adduct + "]" + charge.
///
/// The charge is that of the original text (after the last "]", or final sign without brackets:
/// "M+CH3COO-"), otherwise that of the ionization mode ("+" / "-"), otherwise it is omitted.
/// A sign attached to the M ("M+", "2M-") is the charge of the molecular ion: "[M]+", "[2M]-".
/// An empty adduct stays empty.
fn unknown_adduct_form(original: &str, cleaned: &str, ion_mode: &str) -> String {
    if cleaned.is_empty() {
        return String::new();
    }
    if cleaned.ends_with("M+") || cleaned.ends_with("M-") {
        let (body, sign) = cleaned.split_at(cleaned.len() - 1);
        return format!("[{}]{}", body, sign);
    }
    let written = match original.rfind(']') {
        Some(close) => original[close + 1..].trim().to_string(),
        None => {
            // Without brackets: cleaning may have removed a final sign, which is the written charge
            let stripped = crate::globals_vars::SUB_ADDUCT_PATTERN.replace_all(original, "");
            stripped.get(cleaned.len()..).unwrap_or("").trim().to_string()
        }
    };
    let charge = if crate::globals_vars::ADDUCT_CHARGE_PATTERN.is_match(&written) {
        written
    } else {
        match ion_mode {
            "positive" => "+".to_string(),
            "negative" => "-".to_string(),
            _ => String::new(),
        }
    };
    format!("[{}]{}", cleaned, charge)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> super::super::NormalizerContext {
        let mut pos = HashMap::new();
        pos.insert("M+H".to_string(), "[M+H]+".to_string());
        super::super::NormalizerContext {
            adduct_pos: pos, adduct_neg: HashMap::new(),
            adduct_massdiff_pos: HashMap::new(), adduct_massdiff_neg: HashMap::new(),
            instrument_tree: serde_json::Value::Null,
        }
    }

    fn adduct(raw: &str, ion_mode: &str) -> String {
        let mut m = HashMap::new();
        m.insert("PRECURSORTYPE".to_string(), raw.to_string());
        m.insert("IONMODE".to_string(), ion_mode.to_string());
        m.insert("FILENAME".to_string(), "a.msp".to_string());
        m.insert("INSTRUMENTTYPE".to_string(), "LC-ESI-QTOF".to_string());
        normalize_adduct(m, &context())["PRECURSORTYPE"].clone()
    }

    #[test]
    fn known_adduct_unchanged() {
        assert_eq!(adduct("[M+H]+", "positive"), "[M+H]+");
        assert_eq!(adduct("M+H", ""), "[M+H]+");
    }

    #[test]
    fn unknown_adduct_keeps_brackets_and_charge() {
        // Real cases from the sample (MoNA, MassBank, GNPS)
        assert_eq!(adduct("[M+HCOOH-H]-", "negative"), "[M+HCOOH-H]-");
        assert_eq!(adduct("[M+Hac-H]-", "negative"), "[M+Hac-H]-");
        assert_eq!(adduct("[4M+Ca]2+", "positive"), "[4M+Ca]2+");
        assert_eq!(adduct("[M-C3H6NO2]-", "negative"), "[M-C3H6NO2]-");
        // No brackets nor charge: charge taken from the ionization mode
        assert_eq!(adduct("M-H1", "negative"), "[M-H1]-");
        assert_eq!(adduct("M+NH3", "positive"), "[M+NH3]+");
        assert_eq!(adduct("M+NH3", ""), "[M+NH3]");
        // No brackets, final sign written
        assert_eq!(adduct("M+CH3COO-", "negative"), "[M+CH3COO]-");
        // Molecular ion
        assert_eq!(adduct("M", "positive"), "[M]+");
        assert_eq!(adduct("M+", ""), "[M]+");
        // Empty: stays empty
        assert_eq!(adduct("", "positive"), "");
    }

    #[test]
    fn adduct_of_empty_like_0_name_still_read() {
        // GNPS MGF (CCMSLIB00016152613): name "0 [M-H]-", no adduct field; "0 ..." is an empty value
        let ctx = reduced_real_context();
        let m: HashMap<String, String> = [("NAME", "0 [M-H]-"), ("PRECURSORTYPE", ""), ("IONMODE", "Negative"), ("FILENAME", "ALL_GNPS.mgf"),
            ("INCHI", "InChI=1S/C10H14N5O6P/c1-5-3-15(10(17)12-9(5)16)8-2-6(13-14-11)7(21-8)4-20-22(18)19/h3,6-8,22H,2,4H2,1H3,(H,18,19)(H,12,16,17)"),
            ("PRECURSORMZ", "330.06"), ("SMILES", ""), ("INCHIKEY", ""), ("INSTRUMENTTYPE", ""), ("MSLEVEL", "2")]
            .iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let mut reason = None;
        let out = crate::normalizer::values_normalizer::normalize_values(m, &mut reason, &ctx).expect("kept");
        assert_eq!(out["PRECURSORTYPE"], "[M-H]-");
        assert_eq!(out["NAME"], "");
    }

    #[test]
    fn adduct_written_after_the_structure() {
        let ctx = reduced_real_context();
        let inchi = "InChI=1S/C10H14N5O6P/c1-5-3-15(10(17)12-9(5)16)8-2-6(13-14-11)7(21-8)4-20-22(18)19/h3,6-8,22H,2,4H2,1H3,(H,18,19)(H,12,16,17)";
        // Precursor m/z consistent with the expected adduct (otherwise the adduct / m/z check changes it)
        let base = |name: &str, adduct: &str, inchi_field: &str| -> HashMap<String, String> {
            let mz = if adduct.contains("Cl") || name.contains("Cl") { "366.0373" } else { "330.0607" };
            [("NAME", name), ("PRECURSORTYPE", adduct), ("IONMODE", "Negative"), ("FILENAME", "a.mgf"), ("INCHI", inchi_field),
             ("PRECURSORMZ", mz), ("SMILES", ""), ("INCHIKEY", ""), ("INSTRUMENTTYPE", ""), ("MSLEVEL", "2")]
                .iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
        };
        let mut reason = None;
        // Adduct only after the InChI: taken, and the InChI becomes readable again
        let out = crate::normalizer::values_normalizer::normalize_values(base("Truc", "", &format!("{inchi} [M-H]-")), &mut reason, &ctx).expect("kept");
        assert_eq!(out["PRECURSORTYPE"], "[M-H]-");
        assert_eq!(out["INCHI"], inchi);
        // Adduct already given elsewhere (adduct field): that one stays; the InChI is cleaned anyway
        let out = crate::normalizer::values_normalizer::normalize_values(base("Truc", "[M+Cl]-", &format!("{inchi} [M-H]-")), &mut reason, &ctx).expect("kept");
        assert_eq!(out["PRECURSORTYPE"], "[M+Cl]-");
        assert_eq!(out["INCHI"], inchi);
        // Adduct at the end of the name: takes priority over the structure one
        let out = crate::normalizer::values_normalizer::normalize_values(base("Truc [M+Cl]-", "", &format!("{inchi} [M-H]-")), &mut reason, &ctx).expect("kept");
        assert_eq!(out["PRECURSORTYPE"], "[M+Cl]-");
        // Mass offset ("- 14.016 Da"): not an adduct, nothing is taken
        let (m, a) = adduct_from_structure_fields(base("Truc", "", &format!("{inchi} - 14.016 Da")), &ctx);
        assert!(a.is_none());
        assert!(m["INCHI"].ends_with("Da"));
    }

    #[test]
    fn full_bracketed_adduct_read_from_name() {
        // GNPS MGF (CCMSLIB00012870046): "dapsone [M]-", missing from the tables but written as an adduct
        let ctx = reduced_real_context();
        let m: HashMap<String, String> = [("NAME", "dapsone [M]-"), ("PRECURSORTYPE", ""), ("FILENAME", "ALL_GNPS.mgf")]
            .iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let out = adduct_from_name_if_missing(m, &ctx);
        assert_eq!(out["PRECURSORTYPE"], "[M]-");
        assert_eq!(out["NAME"], "dapsone");
        // Ordinary words: never taken
        for name in ["Vitamin [M]", "Compound M-", "Truc [X]-", "Peptide [Met]-"] {
            let m: HashMap<String, String> = [("NAME", name), ("PRECURSORTYPE", ""), ("FILENAME", "a.mgf")]
                .iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
            assert_eq!(adduct_from_name_if_missing(m, &ctx)["PRECURSORTYPE"], "", "{name}");
        }
    }

    fn reduced_real_context() -> super::super::NormalizerContext {
        // A few adducts of the tables, under their standardized key (as loading_db.rs)
        let mut pos = HashMap::new();
        for (k, v) in [("M+H", "[M+H]+"), ("M+Na", "[M+Na]+"), ("M+H-H2O", "[M+H-H2O]+"), ("M+", "[M]+"), ("2M+Na", "[2M+Na]+")] {
            pos.insert(standardize_adduct_key(k), v.to_string());
        }
        let mut neg = HashMap::new();
        neg.insert(standardize_adduct_key("M-H"), "[M-H]-".to_string());
        neg.insert(standardize_adduct_key("M+Cl"), "[M+Cl]-".to_string());
        super::super::NormalizerContext {
            adduct_pos: pos, adduct_neg: neg,
            adduct_massdiff_pos: HashMap::new(), adduct_massdiff_neg: HashMap::new(),
            instrument_tree: serde_json::Value::Null,
        }
    }

    fn from_name(name: &str, adduct: &str, inst: &str) -> (String, String) {
        let mut m = HashMap::new();
        m.insert("NAME".to_string(), name.to_string());
        m.insert("PRECURSORTYPE".to_string(), adduct.to_string());
        m.insert("FILENAME".to_string(), "ALL_GNPS.mgf".to_string());
        m.insert("INSTRUMENTTYPE".to_string(), inst.to_string());
        let m = adduct_from_name_if_missing(m, &reduced_real_context());
        (m["NAME"].clone(), m["PRECURSORTYPE"].clone())
    }

    #[test]
    fn adduct_read_at_end_of_name() {
        // Real names from the GNPS MGF
        assert_eq!(from_name("3-Des-Microcystein_LR M+H", "", "LC-ESI-qTof"), ("3-Des-Microcystein_LR".into(), "M+H".into()));
        assert_eq!(from_name("Cyclomarin A M+H-H2O", "", ""), ("Cyclomarin A".into(), "M+H-H2O".into()));
        assert_eq!(from_name("Hectochlorin M+Na", "", ""), ("Hectochlorin".into(), "M+Na".into()));
        assert_eq!(from_name("unpublished peptide from CNL 643 M+H", "", ""), ("unpublished peptide from CNL 643".into(), "M+H".into()));
        // Other spellings
        assert_eq!(from_name("Glucose [M-H]-", "", ""), ("Glucose".into(), "[M-H]-".into()));
        assert_eq!(from_name("Glucose (M+Na)", "", ""), ("Glucose".into(), "(M+Na)".into()));
        assert_eq!(from_name("Truc 2M+Na  ", "", ""), ("Truc".into(), "2M+Na".into()));
        // Then normalized like any adduct
        let mut m = HashMap::new();
        m.insert("PRECURSORTYPE".to_string(), "M+H-H2O".to_string());
        m.insert("FILENAME".to_string(), "a.mgf".to_string());
        m.insert("INSTRUMENTTYPE".to_string(), "".to_string());
        assert_eq!(normalize_adduct(m, &reduced_real_context())["PRECURSORTYPE"], "[M+H-H2O]+");
    }

    #[test]
    fn name_without_adduct_unchanged() {
        // Last word that is not an adduct of the tables, or single-word name
        assert_eq!(from_name("Vitamin M", "", ""), ("Vitamin M".into(), "".into()));
        assert_eq!(from_name("Compound X-M+Zz", "", ""), ("Compound X-M+Zz".into(), "".into()));
        assert_eq!(from_name("Tryptophan", "", ""), ("Tryptophan".into(), "".into()));
        assert_eq!(from_name("M+H", "", ""), ("M+H".into(), "".into()));
        assert_eq!(from_name("Acide 2-amino-3-methyl", "", ""), ("Acide 2-amino-3-methyl".into(), "".into()));
        // Adduct already filled in: neither the adduct nor the name change
        assert_eq!(from_name("Hectochlorin M+Na", "[M+H]+", ""), ("Hectochlorin M+Na".into(), "[M+H]+".into()));
        // GC spectrum: not touched
        assert_eq!(from_name("Hectochlorin M+Na", "", "GC-EI-TOF"), ("Hectochlorin M+Na".into(), "".into()));
    }

    #[test]
    fn gc_spectrum_not_touched() {
        let mut m = HashMap::new();
        m.insert("PRECURSORTYPE".to_string(), "M-H1".to_string());
        m.insert("FILENAME".to_string(), "a.msp".to_string());
        m.insert("INSTRUMENTTYPE".to_string(), "GC-EI-TOF".to_string());
        assert_eq!(normalize_adduct(m, &context())["PRECURSORTYPE"], "M-H1");
    }
}
