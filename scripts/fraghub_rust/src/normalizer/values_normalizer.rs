// src/normalizer/values_normalizer.rs
use std::collections::HashMap;

/// Main entry point (orchestrator) for all the normalization steps.
/// 
/// For a Python developer: This is where the whole pipeline is chained.
/// Note the use of `Option<HashMap>`. If a step (such as `delete_no_smiles_no_inchi` 
/// or `check_for_bad_adduct`) decides that the spectrum is invalid, it returns `None`. 
/// The orchestrator catches this `None` via `.is_none()` and stops the chain immediately (equivalent to `return None`).
///
/// # Arguments
/// * `metadata_dict` (HashMap<String, String>): Dictionary containing the spectrum metadata.
/// * `deletion_reason` (&mut Option<String>): Mutable pointer to store the deletion reason.
/// * `context` (&NormalizerContext): Read-only global context (dictionaries loaded in RAM).
///
/// # Returns
/// * `Option<HashMap<String, String>>`: The normalized dictionary, or `None` if the spectrum was rejected.
pub fn normalize_values(
    mut metadata_dict: HashMap<String, String>,
    deletion_reason: &mut Option<String>,
    context: &super::NormalizerContext
) -> Option<HashMap<String, String>> {

    // Original name, kept for step 8: a name such as "0 [M-H]-" (GNPS MGF, compound name "0") is emptied at
    // step 1 ("0 ..." is an empty value), but the adduct written at its end must still be read.
    let raw_name = metadata_dict.get("NAME").cloned();

    // 1. Clean the "null", "nan" values
    metadata_dict = super::normalize_empties::normalize_empties(metadata_dict);
    
    // 1a. "Suspect" spectra (GNPS "Suspect related to ...", structure followed by "- 14.016 Da"): the given
    //     structure is that of a related molecule, not of the measured molecule: deleted
    let metadata_opt = super::delete_no_smiles_no_inchi::delete_suspect(metadata_dict, deletion_reason);
    if metadata_opt.is_none() { return None; }
    metadata_dict = metadata_opt.unwrap();

    // 1b. Adduct written after the structure ("InChI=... [M-H]-"): removed so the structure stays readable;
    //     set aside, used at step 8 only if the adduct is found nowhere else
    let (md, adduct_from_structure) = super::normalize_adduct::adduct_from_structure_fields(metadata_dict, context);
    metadata_dict = md;

    // 2. Fix SMILES/INCHI swaps
    metadata_dict = super::repair_mol_descriptors::repair_mol_descriptors(metadata_dict);

    // 3. Delete if there is no SMILES, no INCHI and no INCHIKEY
    let metadata_opt = super::delete_no_smiles_no_inchi::delete_no_smiles_no_inchi_no_inchikey(metadata_dict, deletion_reason);
    if metadata_opt.is_none() { return None; } // Early exit if the spectrum is bad
    metadata_dict = metadata_opt.unwrap();

    // 3b. Fragmentation method written elsewhere (instrument, origin, library, name): BEFORE steps 4 and 6,
    //     which remove the in silico and instrument hints
    metadata_dict = super::normalize_collision_energy::fragmentation_method_from_text(metadata_dict);
    //     Analyzer written after the energy ("35 eV FT-MS"): removed, put into INSTRUMENTTYPE if that field is empty
    metadata_dict = super::normalize_collision_energy::analyzer_from_collision_energy(metadata_dict);

    // 4. Standardize the in-silico (predicted) status. BEFORE the instrument normalization, to read INSTRUMENTTYPE
    //    as it is in the file (e.g. LipidBlast: "in-silico QTOF"). The following steps modify neither
    //    COMMENT, nor FILENAME, nor PREDICTED; only step 8 modifies NAME (end of the name: energy, InChIKey, adduct)
    //    and reads COMMENT (collision energy).
    metadata_dict = super::normalize_predicted::normalize_predicted(metadata_dict);
    // Internal list of all the "Synon:" lines, read only by normalize_predicted
    metadata_dict.remove(crate::globals_vars::ALL_SYNONS_KEY);

    // Negative chemical ionization written in the original fields (read before steps 5 and 6, which
    // rewrite or remove them): exception to the "GC spectrum without mode = positive" rule of step 9
    let negative_ci = ["IONIZATION", "INSTRUMENTTYPE", "INSTRUMENT", crate::globals_vars::INSTRUMENT_HINTS_KEY].iter()
        .filter_map(|k| metadata_dict.get(*k))
        .any(|v| crate::globals_vars::NEGATIVE_CI_PATTERN.is_match(v));

    // 5. Normalize the ionization method
    metadata_dict = super::normalize_ionization::normalize_ionization(metadata_dict);

    // 6. Determine and normalize the instrument and the resolution from the in-RAM JSON dictionaries
    metadata_dict = super::normalize_instruments_and_resolution::normalize_instruments_and_resolution(metadata_dict, context);

    // 7. Standardize the ionization mode ("positive" / "negative"). BEFORE the adduct: an unknown adduct
    //    written without charge takes it from the ionization mode. Neither step 5 nor step 6 reads IONMODE.
    metadata_dict = super::normalize_ionmode::normalize_ion_mode(metadata_dict);

    // 8. Name: remove the energy and the InChIKey written at the end (MS-DIAL: "Piperine; CE0; MXXW…-N").
    //    Empty adduct: read at the end of the name if written there (GNPS MGF: "Hectochlorin M+Na"), then
    //    normalization of the precursor type (adduct)
    metadata_dict = super::normalize_name::clean_name_suffixes(metadata_dict);
    //    Collision energy still empty: read from the comment, when written unambiguously
    metadata_dict = super::normalize_name::collision_energy_from_comment(metadata_dict);
    metadata_dict = super::normalize_adduct::adduct_from_name_if_missing(metadata_dict, context);
    let empty = |d: &HashMap<String, String>, k: &str| d.get(k).map_or(true, |v| v.trim().is_empty());
    if empty(&metadata_dict, "NAME") && empty(&metadata_dict, "PRECURSORTYPE") {
        if let Some(raw) = raw_name.filter(|n| !n.trim().is_empty()) {
            // Name emptied at step 1: adduct looked for in the original name, the name stays empty
            let mut probe: HashMap<String, String> = HashMap::new();
            for k in ["NAME", "PRECURSORTYPE", "INSTRUMENTTYPE", "FILENAME", crate::globals_vars::INPUT_FILENAME_KEY] {
                if let Some(v) = metadata_dict.get(k) { probe.insert(k.to_string(), v.clone()); }
            }
            probe.insert("NAME".to_string(), raw);
            let probe = super::normalize_adduct::adduct_from_name_if_missing(probe, context);
            if let Some(adduct) = probe.get("PRECURSORTYPE").filter(|a| !a.trim().is_empty()) {
                metadata_dict.insert("PRECURSORTYPE".to_string(), adduct.clone());
            }
        }
    }
    // Last resort: the adduct written after the structure (step 1b)
    if empty(&metadata_dict, "PRECURSORTYPE") {
        if let Some(adduct) = adduct_from_structure {
            metadata_dict.insert("PRECURSORTYPE".to_string(), adduct);
        }
    }
    metadata_dict = super::normalize_adduct::normalize_adduct(metadata_dict, context);

    // 9. Missing or unreadable ionization mode: deduced from the adduct sign ("[M+H]+" -> positive)
    //    GC spectrum without mode nor adduct: positive, except in negative chemical ionization
    metadata_dict = super::normalize_ionmode::ion_mode_from_adduct_if_missing(metadata_dict, negative_ci);

    // 10. Complete the adduct (in silico without adduct, short form "M") BEFORE the m/z recalculation, which needs it
    metadata_dict = super::check_for_bad_adduct::complete_adduct(metadata_dict);

    // 11. Recalculate the missing or invalid PRECURSORMZ with RDKit (C++)
    metadata_dict = super::missing_precursormz_re_calculation::missing_precursormz_re_calculation(metadata_dict, context);

    // 12. Validate Adduct / Ionization Mode consistency, and the presence of the mode; delete otherwise
    let metadata_opt_2 = super::check_for_bad_adduct::check_for_bad_adduct(metadata_dict, deletion_reason, context);
    if metadata_opt_2.is_none() {
        return None;
    }
    metadata_dict = metadata_opt_2.unwrap();

    // 13. Normalize the MS level (e.g. "MS2")
    metadata_dict = super::normalize_ms_level::normalize_ms_level(metadata_dict);

    // 14. Normalize the retention time units to minutes
    metadata_dict = super::normalize_retentiontime::normalize_retention_time(metadata_dict);

    // 15. Unify how the collision energy is written (without unit conversion); the fragmentation method
    //     written with it ("35 CID") goes into FRAGMENTATIONMETHODE if that field is empty
    metadata_dict = super::normalize_collision_energy::normalize_collision_energy(metadata_dict);

    // Wrap the valid, fully normalized dictionary in `Some` to return it.
    Some(metadata_dict)
}
