// src/normalizer/delete_no_smiles_no_inchi.rs
use std::collections::HashMap;

/// Deletes a spectrum if the metadata have none of the three chemical identifiers.
///
/// For a Python developer: In Rust, to indicate that a function may fail or return "Nothing", 
/// the return value is wrapped in an `Option<T>` enum. We return `Some(value)` if valid, and `None` otherwise.
///
/// # Arguments
/// * `metadata_dict` (HashMap<String, String>): Metadata dictionary.
/// * `deletion_reason` (&mut Option<String>): Mutable pointer to report the deletion.
///
/// # Returns
/// * `Option<HashMap<String, String>>`: `Some(dict)` if an identifier exists, otherwise `None`.
pub fn delete_no_smiles_no_inchi_no_inchikey(
    metadata_dict: HashMap<String, String>,
    deletion_reason: &mut Option<String>
) -> Option<HashMap<String, String>> {

    // Check whether the keys exist AND are not empty.
    // `.map_or(false, closure)`: if the field does not exist, return `false`. 
    // Otherwise, apply the anonymous function `|s| !s.is_empty()` to check that the text is not empty.
    let has_smiles = metadata_dict.get("SMILES").map_or(false, |s| !s.is_empty());
    let has_inchi = metadata_dict.get("INCHI").map_or(false, |s| !s.is_empty());
    let has_inchikey = metadata_dict.get("INCHIKEY").map_or(false, |s| !s.is_empty());

    if !has_smiles && !has_inchi && !has_inchikey {
        // Modify the variable pointed to by `deletion_reason` to keep a record of the deletion.
        *deletion_reason = Some("spectrum deleted because it has neither inchi nor smiles nor inchikey".to_string());
        return None; // The dictionary is dropped here, its memory is freed.
    }

    // If at least one identifier is present, "wrap" the valid dictionary in `Some`.
    Some(metadata_dict)
}

/// Deletion reason for "suspect" spectra (GNPS): their structure is that of a related molecule,
/// not that of the measured molecule.
pub const SUSPECT_REASON: &str = "spectrum deleted because its structure is that of a related compound, not of the measured molecule (suspect)";

static MASS_OFFSET: once_cell::sync::Lazy<regex::Regex> =
    once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?i)\s[+-]\s*\d+(?:\.\d+)?\s*Da\s*\W*$").unwrap());

/// Deletes "suspect" spectra: name "Suspect related to ..." (GNPS, unknown molecule related to a
/// known molecule, "with delta m/z -14.016"), or structure followed by a mass offset
/// ("InChI=1S/... - 14.016 Da"). The given structure is not that of the spectrum: FragHub would have annotated it with
/// the known molecule (GNPS JSON / MSP, via InChIKey_smiles), whereas the MGF (without InChIKey) deleted it.
pub fn delete_suspect(
    metadata_dict: HashMap<String, String>,
    deletion_reason: &mut Option<String>
) -> Option<HashMap<String, String>> {
    let name_suspect = metadata_dict.get("NAME")
        .map_or(false, |n| n.trim().trim_matches('"').trim().to_lowercase().starts_with("suspect related to"));
    let offset = ["INCHI", "SMILES"].iter()
        .any(|k| metadata_dict.get(*k).map_or(false, |v| MASS_OFFSET.is_match(v)));
    if name_suspect || offset {
        *deletion_reason = Some(SUSPECT_REASON.to_string());
        return None;
    }
    Some(metadata_dict)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(name: &str, inchi: &str) -> HashMap<String, String> {
        [("NAME", name), ("INCHI", inchi), ("SMILES", "")].iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn suspects_deleted() {
        let mut r = None;
        // Real GNPS cases (CCMSLIB00012162089)
        assert!(delete_suspect(m("Suspect related to Thr-Val-Leu (predicted molecular formula SIRIUS: C14H27N3O5) with delta m/z -14.016", "InChI=1S/C15H29N3O5/c1 - 14.016 Da"), &mut r).is_none());
        assert_eq!(r.as_deref(), Some(SUSPECT_REASON));
        assert!(delete_suspect(m("Truc", "\"InChI=1S/C22H20O11/c1-30 + 18.0106 Da\""), &mut None).is_none());
        // Ordinary spectra kept (adduct, name with "suspect" elsewhere, normal InChI)
        assert!(delete_suspect(m("Quercetin", "InChI=1S/C15H10O7/c16-7-4-10(19)"), &mut None).is_some());
        assert!(delete_suspect(m("Quercetin", "InChI=1S/C15H10O7/c16 [M-H]-"), &mut None).is_some());
        assert!(delete_suspect(m("Not a suspect related to anything", "InChI=1S/C2H6O/c1-2-3"), &mut None).is_some());
        assert!(delete_suspect(m("Candidate Trihydroxylated bile acid", "InChI=1S/C24H40O5/c1"), &mut None).is_some());
    }

    #[test]
    fn without_any_identifier_deleted() {
        let fields = |f: &[(&str, &str)]| -> HashMap<String, String> { f.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect() };
        let mut r = None;
        // No SMILES, no InChI, no InChIKey (fields missing or empty): deleted with its reason
        assert!(delete_no_smiles_no_inchi_no_inchikey(fields(&[("NAME", "X")]), &mut r).is_none());
        assert_eq!(r.as_deref(), Some("spectrum deleted because it has neither inchi nor smiles nor inchikey"));
        assert!(delete_no_smiles_no_inchi_no_inchikey(fields(&[("SMILES", ""), ("INCHI", ""), ("INCHIKEY", "")]), &mut None).is_none());
        // Any one of the three is enough: kept as is, without reason
        for key in ["SMILES", "INCHI", "INCHIKEY"] {
            let mut r = None;
            let kept = delete_no_smiles_no_inchi_no_inchikey(fields(&[("NAME", "X"), (key, "valeur")]), &mut r).expect("kept");
            assert_eq!(kept[key], "valeur");
            assert!(r.is_none());
        }
    }
}
