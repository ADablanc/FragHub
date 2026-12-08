use std::collections::HashMap;

/// Detects whether the spectrum is "in silico" (computer-predicted).
///
/// For a Python developer: if/else if logic is strict in Rust.
/// `String`s must be compared using `==` and `.to_lowercase()`.
///
/// # Arguments
/// * `metadata_dict` (HashMap<String, String>): The spectrum metadata dictionary.
///
/// # Returns
/// * `HashMap<String, String>`: The dictionary with PREDICTED set to "true" or "false".
pub fn normalize_predicted(mut metadata_dict: HashMap<String, String>) -> HashMap<String, String> {
    // Internal key (MoNA origin, tags and library): read here then removed, never written
    let hints = metadata_dict.remove(crate::globals_vars::IN_SILICO_HINTS_KEY).unwrap_or_default();
    let predicted = metadata_dict.get("PREDICTED").cloned().unwrap_or_default();
    if predicted.to_lowercase() == "false" {
        return metadata_dict;
    }

    let comment = metadata_dict.get("COMMENT").cloned().unwrap_or_default();
    let filename = crate::globals_vars::input_filename(&metadata_dict).to_string();
    let name = metadata_dict.get("NAME").cloned().unwrap_or_default();
    let instrument_type = metadata_dict.get("INSTRUMENTTYPE").cloned().unwrap_or_default();
    let spectrum_id = metadata_dict.get("SPECTRUMID").cloned().unwrap_or_default();
    // All the "Synon:" lines of the file (SYNON keeps only the last one), see raw_metadata.rs
    let all_synons = metadata_dict.get(crate::globals_vars::ALL_SYNONS_KEY).cloned().unwrap_or_default();

    // First remove the phrasings that are not about the spectrum ("predicted rt", "theoretical m/z"…)
    let comment_clean = crate::globals_vars::IN_SILICO_EXCLUDE_PATTERN.replace_all(&comment, " ");

    let mut is_predicted = false;

    // `||` is the logical OR (equivalent to `or` in Python).
    if crate::globals_vars::IN_SILICO_PATTERN.is_match(&comment_clean) || predicted.to_lowercase() == "true" {
        is_predicted = true;
    } else if crate::globals_vars::IN_SILICO_STRONG_PATTERN.is_match(&instrument_type) {
        // Raw instrument type value (this step runs before the instrument normalization)
        is_predicted = true;
    } else if crate::globals_vars::IN_SILICO_STRONG_PATTERN.is_match(&all_synons) {
        // MoNA: "Synon: $:07 In-Silico-Spectrum", often followed by another Synon line
        is_predicted = true;
    } else if crate::globals_vars::IN_SILICO_STRONG_PATTERN.is_match(&hints) {
        // MoNA origin ("in-silico.msp"), tags and library ("LipidBlast 2022", "... In-Silico ..."):
        // strong pattern only ("predicted" alone is too ambiguous there, e.g. MassBank "origin=MassBank; Predicted")
        is_predicted = true;
    } else if crate::globals_vars::IN_SILICO_STRONG_PATTERN.is_match(&spectrum_id) {
        // Identifier of an in silico library (MoNA MSP: "DB#: LipidBlast2022_006705", the only hint of
        // the library that the MSP export keeps)
        is_predicted = true;
    } else if !filename.contains("MSMS_Public") {
        // `format!` is the exact equivalent of Python f-strings: f"{filename} {name}"
        let combined = format!("{} {}", filename, name);
        let combined_clean = crate::globals_vars::IN_SILICO_EXCLUDE_PATTERN.replace_all(&combined, " ");
        if crate::globals_vars::IN_SILICO_PATTERN.is_match(&combined_clean) {
            is_predicted = true;
        }
    }

    // The expression `if condition { A } else { B }` can be used to return a value directly.
    // It is the equivalent of `A if condition else B` in Python.
    metadata_dict.insert("PREDICTED".to_string(), if is_predicted { "true".to_string() } else { "false".to_string() });

    metadata_dict
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(fields: &[(&str, &str)]) -> String {
        let m: HashMap<String, String> = fields.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        normalize_predicted(m)["PREDICTED"].clone()
    }

    // --- Experimental spectra that were wrongly classified as in silico ---
    #[test]
    fn predicted_retention_time_is_not_in_silico() {
        assert_eq!(run(&[("COMMENT", r#""SMILES=CCO" "predicted rt rp=5.12" "msn observed rt=5.3""#)]), "false");
        assert_eq!(run(&[("COMMENT", r#""dataset id=MSV000" "predicted rt hilic=3.4""#)]), "false");
        assert_eq!(run(&[("COMMENT", "Predicted retention time: 12.3 min")]), "false");
    }

    #[test]
    fn theoretical_mz_of_annotation_is_not_in_silico() {
        assert_eq!(run(&[("COMMENT", r#""annotation [C6H5-H]+, rule of HR True=1" "theoretical m/z 77.0386, mass diff 0.0002 (2.6 ppm)""#)]), "false");
    }

    #[test]
    fn massbank_predicted_annotation_is_not_in_silico() {
        assert_eq!(run(&[("COMMENT", "DB#=MSBNK-mFam-MC000003; origin=MassBank; Annotation Predicted")]), "false");
        assert_eq!(run(&[("COMMENT", "DB#=MSBNK-mFam-MC000003; origin=MassBank; Annotation Predicted; ID 12")]), "false");
        assert_eq!(run(&[("COMMENT", "DB#=MSBNK-mFam-MC000010; origin=MassBank; Predicted")]), "false");
    }

    #[test]
    fn sirius_formula_and_annotation_level_are_not_in_silico() {
        assert_eq!(run(&[("COMMENT", "predicted molecular formula SIRIUS: C10H12O")]), "false");
        assert_eq!(run(&[("COMMENT", "DB#=MSBNK-RIKEN-PR000001; origin=MassBank; Annotation level-3")]), "false");
    }

    // --- Real in silico spectra: still recognized ---
    #[test]
    fn real_predicted_spectra_are_still_in_silico() {
        assert_eq!(run(&[("COMMENT", r#""origin=Predicted_GC-MS_Spectra_MoNA.mgf""#)]), "true");
        assert_eq!(run(&[("COMMENT", r#""origin=in-silico.msp""#)]), "true");
        assert_eq!(run(&[("COMMENT", "theoretical spectrum")]), "true");
        assert_eq!(run(&[("PREDICTED", "true")]), "true");
        assert_eq!(run(&[("FILENAME", "UNPD_ISDB_R_p01_insilico.mgf"), ("NAME", "x")]), "true");
    }

    #[test]
    fn in_silico_instrument_type_is_detected() {
        // LipidBlast: "Instrument_type: in-silico QTOF"
        assert_eq!(run(&[("INSTRUMENTTYPE", "in-silico QTOF"), ("FILENAME", "LipidBlast.msp")]), "true");
        // "predicted" alone in INSTRUMENTTYPE is not enough
        assert_eq!(run(&[("INSTRUMENTTYPE", "LC-ESI-QTOF"), ("FILENAME", "a.msp")]), "false");
    }

    #[test]
    fn spectrum_prediction_tools_are_in_silico() {
        for c in ["predicted with CFM-ID 4.0", "cfmid", "CFM ID", "theoretical spectrum (QCEIMS)", "QCxMS",
                  "NEIMS model", "MassFormer", "ICEBERG", "SCARF", "3DMolMS", "GRAFF-MS", "FraGNNet", "LipidBlast"] {
            assert_eq!(run(&[("COMMENT", c)]), "true", "{c}");
        }
        assert_eq!(run(&[("FILENAME", "UNPD_ISDB_R_p01.mgf"), ("NAME", "x")]), "true");
        assert_eq!(run(&[("INSTRUMENTTYPE", "QCEIMS"), ("FILENAME", "a.msp")]), "true");
    }

    #[test]
    fn identification_tools_and_lookalikes_are_not_in_silico() {
        // Identification tools mentioned on experimental spectra
        assert_eq!(run(&[("COMMENT", "Ranking 1;; PROPOSED_COMPOUND SIRIUS5_Confidence:biodatabase 0.9")]), "false");
        assert_eq!(run(&[("COMMENT", "data transformation=COMMENT MSFinder 3.5 used to identify precursor")]), "false");
        assert_eq!(run(&[("COMMENT", "MS-FINDER:MsfinderDB (Ranking 1), MetFrag:MsfinderDB (Ranking 2)")]), "false");
        assert_eq!(run(&[("NAME", "Candidate Carnitine (delta mass 14.01; sirius atomic difference: 1C, 2H)"), ("FILENAME", "ALL_GNPS.json")]), "false");
        // "ISDB" in the middle of an InChIKey, "iceberg" in lower case, "scarface"
        assert_eq!(run(&[("COMMENT", "INCHIKEY=AOCCRKXUBBAOQI-GOSISDBHSA-N")]), "false");
        assert_eq!(run(&[("NAME", "iceberg lettuce extract"), ("FILENAME", "a.msp")]), "false");
        assert_eq!(run(&[("NAME", "SCARFACE"), ("FILENAME", "a.msp")]), "false");
    }

    #[test]
    fn identification_clauses_citing_prediction_tools_are_not_in_silico() {
        // MassBank: CFM-ID used to IDENTIFY a measured spectrum
        assert_eq!(run(&[("COMMENT", "Spectral Match to DL-Arginine from NIST14; Ranking 1;; PROPOSED_COMPOUND CFM-ID:MsfinderDB 1; ODKSFYDXXFIFQN; [M+H]+; L-Arginine")]), "false");
        assert_eq!(run(&[("COMMENT", "PROPOSED_MF SIRIUS5_Zodiac 1; C6H14N4O2; [M+H]+")]), "false");
        assert_eq!(run(&[("COMMENT", "SMB Level 2a; Proposed by SIRIUS5_Confidence (FDR < 0.05); Similar")]), "false");
        assert_eq!(run(&[("COMMENT", "Annotation Tentative candidate (Level 3); SMB Level 3c;  ); Supported by CFM-ID:MsfinderDB (Ranking 1), MS-FINDER:MsfinderDB (Ranking 2); Biological context")]), "false");
        assert_eq!(run(&[("COMMENT", "Similarity by SIMILARITY:GNPS (Dot product > 0.7, 3 spectra); Supported by CFM-ID:MsfinderDB (Ranking 1)")]), "false");
        // MoNA
        assert_eq!(run(&[("COMMENT", r#""annotation=MS-FINDER ver 3.52" "biological matrix=leaf""#)]), "false");
        assert_eq!(run(&[("NAME", "Communesin A (identified trough in silico generated spectrum)"), ("FILENAME", "MoNA-export-Experimental_Spectra.msp")]), "false");
        // But a spectrum GENERATED by CFM-ID stays in silico
        assert_eq!(run(&[("COMMENT", "spectrum predicted with CFM-ID 4.0")]), "true");
        assert_eq!(run(&[("COMMENT", "origin=CFM-ID; energy=10")]), "true");
    }

    #[test]
    fn in_silico_hints_and_library_identifier() {
        let hints = crate::globals_vars::IN_SILICO_HINTS_KEY;
        // MoNA: origin, tags, library
        assert_eq!(run(&[(hints, "in-silico.msp")]), "true");
        assert_eq!(run(&[(hints, "LipidBlast 2022, In-Silico")]), "true");
        assert_eq!(run(&[(hints, "LipidBlast In-Silico MS/MS Database for Lipid Identification")]), "true");
        // Strong pattern only: "Predicted" alone (MassBank annotation) is not enough
        assert_eq!(run(&[(hints, "MassBank; Predicted")]), "false");
        assert_eq!(run(&[(hints, "Enveda-180, LC-MS"), ("FILENAME", "a.json")]), "false");
        // The internal key is removed
        let m: HashMap<String, String> = [(hints.to_string(), "in-silico.msp".to_string())].into_iter().collect();
        assert!(!normalize_predicted(m).contains_key(hints));
        // Identifier of an in silico library, with attached version number
        assert_eq!(run(&[("SPECTRUMID", "LipidBlast2022_006705"), ("FILENAME", "MoNA-export-All_Spectra.msp")]), "true");
        assert_eq!(run(&[("COMMENT", "predicted with CFMID4")]), "true");
        // Ordinary identifiers: not in silico
        for id in ["Enveda028909", "MoNA039726", "CCMSLIB00000579359", "MSBNK-RIKEN-PR000001", "AOCCRKXUBBAOQI-GOSISDBHSA-N"] {
            assert_eq!(run(&[("SPECTRUMID", id), ("FILENAME", "a.msp")]), "false", "{id}");
        }
        // An explicit "false" is still respected
        assert_eq!(run(&[("PREDICTED", "false"), (hints, "in-silico.msp")]), "false");
    }

    #[test]
    fn explicit_false_is_kept() {
        assert_eq!(run(&[("PREDICTED", "false"), ("COMMENT", "in silico")]), "false");
    }

    #[test]
    fn in_silico_synon_recognized_even_if_not_last() {
        // Real MoNA case (DMED-FAHFA): the "$:07 In-Silico-Spectrum" line is followed by "$:00in-source"
        let sep = crate::globals_vars::INTERNAL_LIST_SEP;
        let synons = ["$:00 ms2", "$:05 30V CID", "$:07 In-Silico-Spectrum", "$:00in-source"].join(sep);
        assert_eq!(run(&[(crate::globals_vars::ALL_SYNONS_KEY, synons.as_str())]), "true");
        // Ordinary synonyms: not in silico
        let synons = ["Cinchonain Ia, 6TMS", "$:00in-source"].join(sep);
        assert_eq!(run(&[(crate::globals_vars::ALL_SYNONS_KEY, synons.as_str())]), "false");
        // "predicted" alone in a synonym is not enough (strong pattern only)
        assert_eq!(run(&[(crate::globals_vars::ALL_SYNONS_KEY, "predicted metabolite")]), "false");
    }
}
