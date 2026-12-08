// src/normalizer/check_for_bad_adduct.rs
use std::collections::HashMap;

/// Deletion reason for a spectrum whose ionization mode stays unknown (neither written nor deducible from the adduct).
pub const IONMODE_MISSING_REASON: &str =
    "spectrum deleted because its ionization mode is missing or invalid and cannot be deduced from the adduct";

/// Completes the adduct when it is missing or abbreviated. Runs BEFORE the recalculation of the missing m/z,
/// which needs the adduct:
/// - in silico spectrum without adduct: [M+H]+ in positive mode, [M-H]- in negative mode;
/// - short form "M": [M]+ or [M]- depending on the mode.
/// These completions used to be done in check_for_bad_adduct, hence after the recalculation: the missing m/z
/// of these spectra could never be recalculated.
///
/// # Arguments
/// * `metadata_dict` (HashMap<String, String>): Dictionary containing the metadata.
///
/// # Returns
/// * `HashMap<String, String>`: The dictionary, with the adduct completed if needed.
pub fn complete_adduct(mut metadata_dict: HashMap<String, String>) -> HashMap<String, String> {
    let adduct = metadata_dict.get("PRECURSORTYPE").cloned().unwrap_or_default();
    let predicted = metadata_dict.get("PREDICTED").cloned().unwrap_or_default();
    let positive = match metadata_dict.get("IONMODE").map(|s| s.as_str()) {
        Some("positive") => true,
        Some("negative") => false,
        _ => return metadata_dict, // unknown mode: nothing to complete
    };

    if predicted == "true" && adduct.is_empty() {
        let default = if positive { "[M+H]+" } else { "[M-H]-" };
        metadata_dict.insert("PRECURSORTYPE".to_string(), default.to_string());
    } else if adduct == "M" {
        let molecular_ion = if positive { "[M]+" } else { "[M]-" };
        metadata_dict.insert("PRECURSORTYPE".to_string(), molecular_ion.to_string());
    }
    metadata_dict
}

/// Checks that the adduct is consistent with the ionization mode, and that this mode is known.
///
/// For a Python developer: Returns `Option<HashMap>` to propagate a deletion silently.
/// `deletion_reason` is passed by `&mut` so the function can set the reason
/// seen by the final reporter in case of deletion (returning `None`).
///
/// # Arguments
/// * `metadata_dict` (HashMap<String, String>): Dictionary containing the metadata.
/// * `deletion_reason` (&mut Option<String>): Mutable pointer to store the deletion reason.
/// * `context` (&NormalizerContext): Reference dictionaries for the adducts.
///
/// # Returns
/// * `Option<HashMap<String, String>>`: Valid dictionary or `None` if inconsistent.
pub fn check_for_bad_adduct(
    metadata_dict: HashMap<String, String>,
    deletion_reason: &mut Option<String>,
    context: &super::NormalizerContext
) -> Option<HashMap<String, String>> {

    let adduct = metadata_dict.get("PRECURSORTYPE").cloned().unwrap_or_default();
    let ion_mode = metadata_dict.get("IONMODE").cloned().unwrap_or_default();
    let instrument_type = metadata_dict.get("INSTRUMENTTYPE").cloned().unwrap_or_default();
    let filename = crate::globals_vars::input_filename(&metadata_dict).to_string();

    // 1. GC spectra (electron ionization): no adduct, this is normal
    if crate::globals_vars::is_gc_spectrum(&filename, &instrument_type) && adduct.is_empty() {
        return keep_if_ion_mode_known(metadata_dict, &ion_mode, deletion_reason);
    }

    // 2. Validate the adduct format
    if !crate::globals_vars::IS_ADDUCT_PATTERN.is_match(&adduct) {
        *deletion_reason = Some("spectrum deleted because its adduct field is empty or the value entered is not an adduct".to_string());
        return None; // Spectrum deleted
    }

    // 3. Validate Adduct / Ion Mode consistency using the in-RAM dictionaries (`context.adduct_massdiff_neg`)
    if ion_mode == "positive" {
        if context.adduct_massdiff_neg.contains_key(&adduct) {
            *deletion_reason = Some("spectrum deleted because the adduct corresponds to the wrong ionization mode (neg adduct in pos ionmode).".to_string());
            return None;
        }
    } else if ion_mode == "negative" {
        if context.adduct_massdiff_pos.contains_key(&adduct) {
            *deletion_reason = Some("spectrum deleted because the adduct corresponds to the wrong ionization mode (pos adduct in neg ionmode).".to_string());
            return None;
        }
    }

    // 4. The ionization mode must be known (otherwise the spectrum can be filed neither in POS nor in NEG:
    //    it used to vanish at the splitter without appearing in DELETED_SPECTRUMS)
    keep_if_ion_mode_known(metadata_dict, &ion_mode, deletion_reason)
}

/// Keeps the spectrum if its ionization mode is "positive" or "negative", otherwise deletes it with a reason.
fn keep_if_ion_mode_known(
    metadata_dict: HashMap<String, String>,
    ion_mode: &str,
    deletion_reason: &mut Option<String>,
) -> Option<HashMap<String, String>> {
    if ion_mode == "positive" || ion_mode == "negative" {
        Some(metadata_dict)
    } else {
        *deletion_reason = Some(IONMODE_MISSING_REASON.to_string());
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> super::super::NormalizerContext {
        super::super::NormalizerContext {
            adduct_pos: HashMap::new(), adduct_neg: HashMap::new(),
            adduct_massdiff_pos: HashMap::new(), adduct_massdiff_neg: HashMap::new(),
            instrument_tree: serde_json::Value::Null,
        }
    }

    fn fields(f: &[(&str, &str)]) -> HashMap<String, String> {
        f.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn check(f: &[(&str, &str)]) -> bool {
        let mut reason = None;
        check_for_bad_adduct(fields(f), &mut reason, &context()).is_some()
    }

    fn reason(f: &[(&str, &str)]) -> Option<String> {
        let mut reason = None;
        check_for_bad_adduct(fields(f), &mut reason, &context());
        reason
    }

    #[test]
    fn gc_and_ei_spectra_without_adduct_kept() {
        // Real cases wrongly deleted before (MoNA, MassBank): electron ionization, no adduct
        assert!(check(&[("INSTRUMENTTYPE", "EI-B"), ("IONMODE", "positive"), ("FILENAME", "MoNA.msp")]));
        assert!(check(&[("INSTRUMENTTYPE", "EI-EBEB"), ("IONMODE", "positive"), ("FILENAME", "MassBank.msp")]));
        assert!(check(&[("INSTRUMENTTYPE", "GC-EI-TOF"), ("IONMODE", "positive"), ("FILENAME", "a.msp")]));
        // File marked _GC (README), unknown instrument type
        assert!(check(&[("INSTRUMENTTYPE", ""), ("IONMODE", "positive"), ("FILENAME", "lib_GC.msp")]));
    }

    #[test]
    fn lc_spectrum_without_adduct_still_deleted() {
        assert!(!check(&[("INSTRUMENTTYPE", "LC-ESI-QTOF"), ("IONMODE", "positive"), ("FILENAME", "a.msp")]));
        assert!(!check(&[("INSTRUMENTTYPE", ""), ("IONMODE", "positive"), ("FILENAME", "a.msp")]));
    }

    #[test]
    fn unknown_mode_deleted_with_a_reason() {
        // Before: kept here, then lost without trace at the splitter
        let r = reason(&[("PRECURSORTYPE", "[M+H]"), ("IONMODE", ""), ("FILENAME", "a.msp")]);
        assert_eq!(r.as_deref(), Some(IONMODE_MISSING_REASON));
        let r = reason(&[("INSTRUMENTTYPE", "GC-EI-TOF"), ("IONMODE", ""), ("FILENAME", "a.msp")]);
        assert_eq!(r.as_deref(), Some(IONMODE_MISSING_REASON));
        // Invalid adduct: the "adduct" reason still takes priority, as before
        let r = reason(&[("PRECURSORTYPE", ""), ("IONMODE", ""), ("FILENAME", "a.msp")]);
        assert!(r.unwrap().contains("adduct field is empty"));
        // Known mode: kept
        assert!(check(&[("PRECURSORTYPE", "[M+H]+"), ("IONMODE", "positive"), ("FILENAME", "a.msp")]));
    }

    #[test]
    fn adduct_completed_before_mz_recalculation() {
        let m = complete_adduct(fields(&[("PREDICTED", "true"), ("PRECURSORTYPE", ""), ("IONMODE", "positive")]));
        assert_eq!(m["PRECURSORTYPE"], "[M+H]+");
        let m = complete_adduct(fields(&[("PREDICTED", "true"), ("PRECURSORTYPE", ""), ("IONMODE", "negative")]));
        assert_eq!(m["PRECURSORTYPE"], "[M-H]-");
        let m = complete_adduct(fields(&[("PREDICTED", "false"), ("PRECURSORTYPE", "M"), ("IONMODE", "negative")]));
        assert_eq!(m["PRECURSORTYPE"], "[M]-");
        // Experimental without adduct, or unknown mode: unchanged
        let m = complete_adduct(fields(&[("PREDICTED", "false"), ("PRECURSORTYPE", ""), ("IONMODE", "positive")]));
        assert_eq!(m["PRECURSORTYPE"], "");
        let m = complete_adduct(fields(&[("PREDICTED", "true"), ("PRECURSORTYPE", ""), ("IONMODE", "")]));
        assert_eq!(m["PRECURSORTYPE"], "");
        // Adduct already present: unchanged
        let m = complete_adduct(fields(&[("PREDICTED", "true"), ("PRECURSORTYPE", "[M+Na]+"), ("IONMODE", "positive")]));
        assert_eq!(m["PRECURSORTYPE"], "[M+Na]+");
    }

    #[test]
    fn adduct_of_wrong_mode_deleted() {
        // Adduct tables filled as from datas/adduct_to_convert.csv
        let mut c = context();
        c.adduct_massdiff_pos.insert("[M+H]+".to_string(), 1.007276);
        c.adduct_massdiff_neg.insert("[M-H]-".to_string(), -1.007276);
        let run = |adduct: &str, mode: &str| {
            let mut reason = None;
            let kept = check_for_bad_adduct(fields(&[("PRECURSORTYPE", adduct), ("IONMODE", mode), ("FILENAME", "a.msp")]), &mut reason, &c).is_some();
            (kept, reason.unwrap_or_default())
        };
        let (kept, reason) = run("[M-H]-", "positive");
        assert!(!kept && reason.contains("neg adduct in pos ionmode"), "{reason}");
        let (kept, reason) = run("[M+H]+", "negative");
        assert!(!kept && reason.contains("pos adduct in neg ionmode"), "{reason}");
        // Adduct of the right mode, or well-formed adduct missing from the tables: kept
        assert!(run("[M+H]+", "positive").0);
        assert!(run("[M-H]-", "negative").0);
        assert!(run("[M+Foo]+", "positive").0);
        // Text that does not look like an adduct: deleted
        let (kept, reason) = run("pas un adduit", "positive");
        assert!(!kept && reason.contains("not an adduct"), "{reason}");
    }
}
