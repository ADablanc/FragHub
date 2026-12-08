// src/normalizer/repair_mol_descriptors.rs
use std::collections::HashMap;

/// Repairs the 'INCHI' value by making sure it starts with "InChI=".
///
/// For a Python developer: This function replaces a block of text with a regular expression.
///
/// # Arguments
/// * `metadata_dict` (HashMap<String, String>): The spectrum metadata dictionary.
///
/// # Returns
/// * `HashMap<String, String>`: The dictionary with the repaired INCHI field.
pub fn repair_inchi(mut metadata_dict: HashMap<String, String>) -> HashMap<String, String> {
    // `if let Some(inchi)` cleanly handles the case where the "INCHI" key does not exist in the dictionary.
    // `.get()` returns an `Option<&String>`, so we extract a reference to the text.
    if let Some(inchi) = metadata_dict.get("INCHI") {
        if !inchi.is_empty() {
            // Regex replacement equivalent to Python's `re.sub`.
            // `.into_owned()` converts the `Cow<str>` (Copy-On-Write) returned by `replace` 
            // into a real, independent `String`. This is highly optimized in Rust.
            let repaired = crate::globals_vars::REPAIR_INCHI_PATTERN
                .replace(inchi, "InChI=")
                .into_owned();
                
            // `.insert()` replaces the old value if the key already exists.
            // In Rust, "INCHI" is a static view (`&str`), `.to_string()` must be called to allocate it on the heap (`String`).
            metadata_dict.insert("INCHI".to_string(), repaired);
        }
    }
    metadata_dict
}

/// Fixes misplacements between SMILES, INCHI and INCHIKEY.
/// 
/// For a Python developer: Replaces the field-moving logic. Instead of copying 
/// `dict["A"] = dict["B"]`, we clone (`.clone()`) because Rust forbids two variables from owning
/// the same string in memory.
///
/// # Arguments
/// * `metadata_dict` (HashMap<String, String>): The spectrum metadata dictionary.
///
/// # Returns
/// * `HashMap<String, String>`: The dictionary with the molecular descriptors in the right places.
/// Removes the spaces and quotes around a value ("\"InChI=1S/...\"" -> "InChI=1S/...").
/// Real case (GNPS JSON): an InChI written in quotes was no longer recognized as an InChI; taken for a
/// SMILES, it replaced the real SMILES of the spectrum and the InChI was emptied.
fn strip_quotes(v: &str) -> &str {
    let mut s = v.trim();
    while s.len() >= 2 && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\''))) {
        s = s[1..s.len() - 1].trim();
    }
    s
}

/// Does the text really look like a SMILES? Outside brackets, only the atom letters of the
/// organic subset are allowed (B, C, N, O, P, S, F, Cl, Br, I and b, c, n, o, p, s); inside
/// brackets, any atom ([Na+], [C@@H], [nH]...). Digits and bond, ring, charge and
/// stereo symbols allowed; no space. "ZZORFUFYDOWNEF-UHFFFAOYAR" (Z, R, U, Y...) or a name do not pass.
fn looks_like_smiles(s: &str) -> bool {
    let s = s.trim();
    if s.is_empty() { return false; }
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut atoms = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '[' => {
                let close = match chars[i..].iter().position(|&x| x == ']') { Some(p) => i + p, None => return false };
                if close == i + 1 { return false; }
                atoms += 1;
                i = close + 1;
                continue;
            }
            'C' if chars.get(i + 1) == Some(&'l') => { atoms += 1; i += 2; continue; }
            'B' if chars.get(i + 1) == Some(&'r') => { atoms += 1; i += 2; continue; }
            'B' | 'C' | 'N' | 'O' | 'P' | 'S' | 'F' | 'I' | 'b' | 'c' | 'n' | 'o' | 'p' | 's' => atoms += 1,
            '0'..='9' | '(' | ')' | '=' | '#' | '$' | '/' | '\\' | '@' | '+' | '-' | '.' | '%' | ':' | '*' | '~' => {}
            _ => return false,
        }
        i += 1;
    }
    atoms > 0
}

pub fn repair_mol_descriptors(mut metadata_dict: HashMap<String, String>) -> HashMap<String, String> {
    for key in ["SMILES", "INCHI", "INCHIKEY"] {
        if let Some(v) = metadata_dict.get(key) {
            let s = strip_quotes(v);
            if s.len() != v.len() {
                let s = s.to_string();
                metadata_dict.insert(key.to_string(), s);
            }
        }
    }
    // `.cloned()` creates a real copy of the String so we can manipulate it.
    // `.unwrap_or_default()` returns an empty string `""` if the key did not exist (instead of crashing).
    let smiles = metadata_dict.get("SMILES").cloned().unwrap_or_default();
    let inchi = metadata_dict.get("INCHI").cloned().unwrap_or_default();
    let inchikey = metadata_dict.get("INCHIKEY").cloned().unwrap_or_default();

    // --- Initial check ---
    if crate::globals_vars::SMILES_PATTERN.is_match(&smiles) &&
        crate::globals_vars::INCHI_PATTERN.is_match(&inchi) &&
        crate::globals_vars::INCHIKEY_PATTERN.is_match(&inchikey)
    {
        return repair_inchi(metadata_dict); // Early return if everything is fine.
    }

    // --- Cross-Field Repair logic ---
    // A value stored in the wrong field is moved only if it really has the expected form
    // (looks_like_smiles, INCHI_STRICT_PATTERN, INCHIKEY_FULL_PATTERN) AND the right field is empty (or, for
    // the InChIKey, does not contain a valid InChIKey): it never overwrites a file value. It is
    // always removed from the wrong field; RDKit then recomputes what is missing from the structure.
    // Real cases: MoNA EMBL-MCF "inchikey = ZZORFUFYDOWNEF-UHFFFAOYAR" (damaged InChIKey) taken for a SMILES
    // and overwriting the right SMILES; GNPS JSON INCHI_AUX = "InChI=... [M-H]-" overwriting the right InChI.
    let empty = |d: &HashMap<String, String>, k: &str| d.get(k).map_or(true, |v| v.trim().is_empty());

    // 1. SMILES found in the INCHI field
    if looks_like_smiles(&inchi) && !crate::globals_vars::INCHI_PATTERN.is_match(&inchi)
        && !crate::globals_vars::INCHIKEY_FULL_PATTERN.is_match(&inchi)
    {
        if empty(&metadata_dict, "SMILES") {
            metadata_dict.insert("SMILES".to_string(), inchi.clone());
        }
        metadata_dict.insert("INCHI".to_string(), String::new());
    }

    // 2. SMILES found in the INCHIKEY field
    if looks_like_smiles(&inchikey) && !crate::globals_vars::INCHI_PATTERN.is_match(&inchikey)
        && !crate::globals_vars::INCHIKEY_PATTERN.is_match(&inchikey)
    {
        if empty(&metadata_dict, "SMILES") {
            metadata_dict.insert("SMILES".to_string(), inchikey.clone());
        }
        metadata_dict.insert("INCHIKEY".to_string(), String::new());
    }

    // 3. INCHI found in the SMILES field
    if crate::globals_vars::INCHI_PATTERN.is_match(&smiles) {
        if crate::globals_vars::INCHI_STRICT_PATTERN.is_match(&smiles) && empty(&metadata_dict, "INCHI") {
            metadata_dict.insert("INCHI".to_string(), smiles.clone());
        }
        metadata_dict.insert("SMILES".to_string(), String::new());
    }

    // 4. INCHI found in the INCHIKEY field (GNPS JSON: INCHI_AUX = "InChI=... [M-H]-", sometimes of another
    //    molecule: not a valid InChI because of the adduct, it is only removed)
    if crate::globals_vars::INCHI_PATTERN.is_match(&inchikey) {
        if crate::globals_vars::INCHI_STRICT_PATTERN.is_match(&inchikey) && empty(&metadata_dict, "INCHI") {
            metadata_dict.insert("INCHI".to_string(), inchikey.clone());
        }
        metadata_dict.insert("INCHIKEY".to_string(), String::new());
    }

    let has_key = |d: &HashMap<String, String>| d.get("INCHIKEY")
        .map_or(false, |v| crate::globals_vars::INCHIKEY_FULL_PATTERN.is_match(v));

    // 5. INCHIKEY found in the INCHI field
    if crate::globals_vars::INCHIKEY_FULL_PATTERN.is_match(&inchi) {
        if !has_key(&metadata_dict) {
            metadata_dict.insert("INCHIKEY".to_string(), inchi.trim().to_string());
        }
        metadata_dict.insert("INCHI".to_string(), String::new());
    }

    // 6. INCHIKEY found in the SMILES field
    if crate::globals_vars::INCHIKEY_FULL_PATTERN.is_match(&smiles) {
        if !has_key(&metadata_dict) {
            metadata_dict.insert("INCHIKEY".to_string(), smiles.trim().to_string());
        }
        metadata_dict.insert("SMILES".to_string(), String::new());
    }

    // Final step: secure the InChI prefix
    repair_inchi(metadata_dict)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(smiles: &str, inchi: &str, inchikey: &str) -> HashMap<String, String> {
        let mut m = HashMap::new();
        m.insert("SMILES".to_string(), smiles.to_string());
        m.insert("INCHI".to_string(), inchi.to_string());
        m.insert("INCHIKEY".to_string(), inchikey.to_string());
        m
    }

    #[test]
    fn quoted_inchi_recognized() {
        // GNPS JSON (CCMSLIB00010152168): INCHI written in quotes
        let smiles = "C[C@H]1CN(Cc2ccc(CC(=O)N3CCC(Nc4cc(F)ccc4)CC3)cc2)CCN1";
        let out = repair_mol_descriptors(meta(smiles, "\"InChI=1S/C25H33FN4O/c1-19-17-29\"", "RZKDEGZIFSJVNA-IBGZPJMESA-N"));
        assert_eq!(out["SMILES"], smiles);
        assert_eq!(out["INCHI"], "InChI=1S/C25H33FN4O/c1-19-17-29");
        assert_eq!(out["INCHIKEY"], "RZKDEGZIFSJVNA-IBGZPJMESA-N");
        // Value without quotes: unchanged
        let out = repair_mol_descriptors(meta(smiles, "InChI=1S/C25H33FN4O/c1", ""));
        assert_eq!(out["INCHI"], "InChI=1S/C25H33FN4O/c1");
    }

    #[test]
    fn lipid_smiles_is_not_taken_for_an_inchikey() {
        // Palmitic acid: 16 consecutive letters, no InChIKey.
        let out = repair_mol_descriptors(meta("CCCCCCCCCCCCCCCC(=O)O", "", ""));
        assert_eq!(out["SMILES"], "CCCCCCCCCCCCCCCC(=O)O");
        assert_eq!(out["INCHIKEY"], "");
    }

    #[test]
    fn pure_carbon_chain_smiles_is_kept() {
        // Tetradecane: exactly 14 "C", shape of a short InChIKey.
        let out = repair_mol_descriptors(meta("CCCCCCCCCCCCCC", "", ""));
        assert_eq!(out["SMILES"], "CCCCCCCCCCCCCC");
        assert_eq!(out["INCHIKEY"], "");
    }

    #[test]
    fn stereo_smiles_is_not_taken_for_an_inchi() {
        // Oleic acid (cis double bond written with "/C=C\\").
        let smiles = "CCCCCCCC/C=C\\CCCCCCCC(=O)O";
        let out = repair_mol_descriptors(meta(smiles, "", ""));
        assert_eq!(out["SMILES"], smiles);
        assert_eq!(out["INCHI"], "");
        // Other stereo form with "/C/".
        let smiles2 = "C/C=C/C(=O)O";
        let out2 = repair_mol_descriptors(meta(smiles2, "", ""));
        assert_eq!(out2["SMILES"], smiles2);
        assert_eq!(out2["INCHI"], "");
    }

    #[test]
    fn inchi_from_inchikey_field_does_not_overwrite_right_inchi() {
        // Real GNPS JSON case (CCMSLIB00016154064): INCHI_AUX, stored in INCHIKEY, is the InChI of another molecule
        let good = "InChI=1S/C11H14N2O7/c1-5(14)19-4-6-8(16)9(17)10(20-6)13-3-2-7(15)12-11(13)18/h2-3,6,8-10,16-17H,4H2,1H3,(H,12,15,18)";
        let aux = "InChI=1S/C9H11FN6O4/c10-5-6(18)9(3-17,14-15-12)20-7(5)16-2-1-4(11)13-8(16)19/h1-2,5-7,17-18H,3H2,(H2,11,13,19) [M-H]-";
        let out = repair_mol_descriptors(meta("CC(=O)OCC1OC(n2ccc(=O)[nH]c2=O)C(O)C1O", good, aux));
        assert_eq!(out["INCHI"], good);
        assert_eq!(out["INCHIKEY"], "");
        // Empty INCHI: the InChI from the INCHIKEY field is still recovered
        let out = repair_mol_descriptors(meta("", "", good));
        assert_eq!(out["INCHI"], good);
        assert_eq!(out["INCHIKEY"], "");
    }

    #[test]
    fn damaged_inchikey_not_taken_for_a_smiles() {
        // Real MoNA JSON case (EMBL_MCF_2_0_HRMS_Library000498): damaged InChIKey from the submitter
        let smiles = "COc1cc(nc(n1)OC)NS(=O)(=O)c2ccc(cc2)N";
        let out = repair_mol_descriptors(meta(smiles, "", "ZZORFUFYDOWNEF-UHFFFAOYAR"));
        assert_eq!(out["SMILES"], smiles);
        // A real misplaced value is moved only if the right field is empty
        let out = repair_mol_descriptors(meta("", "", smiles));
        assert_eq!(out["SMILES"], smiles);
        assert_eq!(out["INCHIKEY"], "");
        let out = repair_mol_descriptors(meta("CCO", "", "OCC"));
        assert_eq!(out["SMILES"], "CCO");
        assert_eq!(out["INCHIKEY"], "");
        // InChIKey in INCHI: does not replace a valid InChIKey
        let out = repair_mol_descriptors(meta("CCO", "AAAAAAAAAAAAAA-BBBBBBBBBB-N", "LFQSCWFLJHTTHZ-UHFFFAOYSA-N"));
        assert_eq!(out["INCHIKEY"], "LFQSCWFLJHTTHZ-UHFFFAOYSA-N");
        assert_eq!(out["INCHI"], "");
    }

    #[test]
    fn smiles_shape() {
        for ok in ["CCO", "c1ccccc1", "C[C@@H](N)C(=O)O", "[Na+].[Cl-]", "OC(=O)C(Cl)Br", "C/C=C\\C", "[nH]1cccc1", "CN1C=NC2=C1C(=O)N(C(=O)N2C)C"] {
            assert!(looks_like_smiles(ok), "{ok}");
        }
        for bad in ["ZZORFUFYDOWNEF-UHFFFAOYAR", "LFQSCWFLJHTTHZ-UHFFFAOYSA-N", "Caffeine", "N/A", "InChI=1S/C2H6O", "C C O", "", "[Na+"] {
            assert!(!looks_like_smiles(bad), "{bad}");
        }
        assert!(crate::globals_vars::INCHI_STRICT_PATTERN.is_match("InChI=1S/C2H6O/c1-2-3/h3H,2H2,1H3"));
        assert!(!crate::globals_vars::INCHI_STRICT_PATTERN.is_match("InChI=1S/C10H13N5O5/c11-8 [M-H]-"));
    }

    #[test]
    fn real_misplacements_are_still_repaired() {
        let inchi = "InChI=1S/C2H6O/c1-2-3/h3H,2H2,1H3";
        let key = "LFQSCWFLJHTTHZ-UHFFFAOYSA-N";
        // InChI stored in SMILES
        let out = repair_mol_descriptors(meta(inchi, "", key));
        assert_eq!(out["INCHI"], inchi);
        assert_eq!(out["SMILES"], "");
        // InChIKey stored in SMILES
        let out = repair_mol_descriptors(meta(key, inchi, ""));
        assert_eq!(out["INCHIKEY"], key);
        assert_eq!(out["SMILES"], "");
        // SMILES stored in INCHI
        let out = repair_mol_descriptors(meta("", "CCO(C)CCN", key));
        assert_eq!(out["SMILES"], "CCO(C)CCN");
        assert_eq!(out["INCHI"], "");
    }

    #[test]
    fn inchi_prefix_is_repaired() {
        let out = repair_mol_descriptors(meta("CCO", "1S/C2H6O/c1-2-3/h3H,2H2,1H3", ""));
        assert_eq!(out["INCHI"], "InChI=1S/C2H6O/c1-2-3/h3H,2H2,1H3");
        let out = repair_mol_descriptors(meta("CCO", "InChI=InChI=1S/C2H6O/c1-2-3/h3H,2H2,1H3", ""));
        assert_eq!(out["INCHI"], "InChI=1S/C2H6O/c1-2-3/h3H,2H2,1H3");
    }

    #[test]
    fn inchikey_field_validation() {
        use crate::globals_vars::INCHIKEY_PATTERN as P;
        assert!(P.is_match("LFQSCWFLJHTTHZ-UHFFFAOYSA-N"));
        assert!(P.is_match(" LFQSCWFLJHTTHZ-UHFFFAOYSA-N "));
        assert!(P.is_match("LFQSCWFLJHTTHZ"));
        assert!(!P.is_match("CCCCCCCCCCCCCCCC(=O)O"));
        assert!(!P.is_match("NOT FOUND LFQSCWFLJHTTHZ-UHFFFAOYSA-N"));
    }
}
