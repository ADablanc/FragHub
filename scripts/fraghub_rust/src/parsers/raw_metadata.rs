// src/parsers/raw_metadata.rs
use std::collections::HashMap;

/// Fields whose NAME says the value is in seconds (MGF format: RTINSECONDS).
/// Without this marking, the RTINSECONDS -> RT renaming (key_to_convert.csv) lost the unit, and the bare number
/// was taken as minutes (default rule, which remains true for all other fields).
const SECONDS_KEYS: &[&str] = &["rtinseconds"];

/// Keeps the unit carried by the field name: "70.99" from an RTINSECONDS field becomes "70.99 s",
/// which normalize_retention_time then converts to minutes. Any other value is returned as is.
pub fn keep_unit_from_key(raw_key: &str, value: String) -> String {
    if SECONDS_KEYS.contains(&raw_key) {
        let t = value.trim();
        if t.replace(',', ".").parse::<f64>().map_or(false, |x| x.is_finite()) {
            return format!("{t} s");
        }
    }
    value
}

/// Raw metadata of a spectrum (before renaming to FragHub keys), which remembers
/// the order in which the fields appear in the file.
///
/// Why: several raw fields can give the same FragHub key
/// (e.g. INSTRUMENT_TYPE and SOURCE_INSTRUMENT → INSTRUMENTTYPE, see key_to_convert.csv).
/// Previously, the fields were stored in a HashMap, whose iteration order is randomised
/// at each launch: the value kept changed from one run to another.
///
/// Rules (identical for MSP, MGF and JSON):
/// - two DIFFERENT fields giving the same FragHub key: the first one in the file wins, UNLESS its
///   value is empty or a written "empty" (N/A, nan, unknown...: EMPTY_PATTERN, the rule of
///   normalize_empties): a following field with a real value replaces it. E.g. GNPS JSON:
///   INCHI_AUX = "N/A" no longer blocks InChIKey_smiles;
/// - the SAME field present several times (e.g. several "Synon:" lines): the last value
///   wins, as before. For "Synon", all values are also kept in the internal key
///   ALL_SYNONS (never written), read by the in silico detection;
/// - file name: the reader puts the name and hash (FILEHASH) of the input file at the top of the
///   spectrum. FILENAME takes the file name from the original database if the spectrum gives one (the
///   spectrum's FILENAME field, e.g. MSnLib MGF "FILENAME=…mzML", GNPS MGF "FILENAME=…mgf", or a synonym:
///   GNPS JSON "source_file"...), otherwise the input file name. The input file name is
///   always kept in the internal key INPUT_FILENAME (never written), read by the rules that
///   recognise a file by its name. FILEHASH stays the input file's hash;
/// - numbered collision energies (Spectraverse: COLLISION_ENERGY_1, _2, _3): merged into a
///   single value "e1, e2, e3" (empty or "nan" values ignored), read as COLLISION_ENERGY_1;
///   according to the Spectraverse paper, a ramp fills fields 1 and 2, steps fill fields 1, 2 and 3:
///   "Ramp e1, e2" or "Stepped e1, e2, e3" in exactly these two cases, neutral list otherwise;
///   unit "eV" added only for a certain Spectraverse spectrum (TITLE "SPECTRAVERSE" followed by digits and
///   NORMALIZED_COLLISION_ENERGY fields present): the paper gives it, the file does not write it.
#[derive(Default)]
pub struct RawMetadata {
    values: HashMap<String, String>,
    order: Vec<String>,
    synons: Vec<String>,
    /// First filled FILENAME field coming from the spectrum itself (after the reader's one)
    source_filename: Option<String>,
}

impl RawMetadata {
    pub fn with_capacity(n: usize) -> Self {
        RawMetadata { values: HashMap::with_capacity(n), order: Vec::with_capacity(n), synons: Vec::new(), source_filename: None }
    }

    /// Adds (or replaces) a field. A field already present keeps its original position.
    /// FILENAME / FILEHASH: the first value (the reader's) is kept; a FILENAME coming
    /// later from the spectrum is set aside as the file name from the original database.
    pub fn insert(&mut self, key: String, value: String) {
        if key == "synon" {
            self.synons.push(value.clone());
        }
        if self.values.contains_key(&key) {
            if key == "filename" && self.source_filename.is_none() && !is_empty_value(&value) {
                self.source_filename = Some(value.trim().to_string());
            }
            if READER_KEYS.contains(&key.as_str()) {
                return;
            }
            // A valid InChI is not replaced by a value that is not one: the Comments of the MoNA MSP
            // give "InChI=InChI=1S/..." then the "inchi=1" flag, which overwrote the InChI (stereo layer lost)
            if is_inchi(&self.values[&key]) && !is_inchi(&value) {
                return;
            }
        } else {
            self.order.push(key.clone());
        }
        self.values.insert(key, value);
    }

    /// Adds a field only if it is missing, or if its current value is empty (EMPTY_PATTERN).
    /// Used for fallback values, e.g. MoNA "computed" values (JSON), which must not
    /// replace the original value.
    pub fn insert_if_absent(&mut self, key: String, value: String) {
        let absent = self.values.get(&key).map_or(true, |v| is_empty_value(v));
        if absent {
            self.insert(key, value);
        }
    }

    /// Merges COLLISION_ENERGY_1, _2, _3... (Spectraverse) into a single value in COLLISION_ENERGY_1.
    /// Only fields 1 and 2 filled: ramp; fields 1, 2 and 3 filled: steps (Spectraverse paper,
    /// Gupta et al., Anal. Chem. 2026, doi 10.1021/acs.analchem.5c06256). Values in eV according to the same paper:
    /// unit added only if the spectrum is surely a Spectraverse spectrum.
    fn merge_numbered_collision_energies(&mut self) {
        let mut parts = Vec::new();
        // Numbers of the filled fields
        let mut filled = Vec::new();
        for i in 1..=9 {
            match self.values.get(&format!("collision_energy_{i}")) {
                Some(v) if !is_empty_value(v) => {
                    parts.push(v.trim().to_string());
                    filled.push(i);
                }
                Some(_) => {}
                None => break,
            }
        }
        if !parts.is_empty() {
            let prefix = match filled.as_slice() {
                [1, 2] => "Ramp ",
                [1, 2, 3] => "Stepped ",
                _ => "",
            };
            // Spectraverse spectrum: identifier "SPECTRAVERSE0000000001" and numbered normalized energies
            let spectraverse = self.values.get("title").map_or(false, |t| {
                let t = t.trim();
                t.len() > "SPECTRAVERSE".len()
                    && t.starts_with("SPECTRAVERSE")
                    && t["SPECTRAVERSE".len()..].chars().all(|c| c.is_ascii_digit())
            }) && self.values.contains_key("normalized_collision_energy_1");
            // Bare numbers (no unit written): the only condition for adding the unit
            let numbers_only = parts.iter().all(|p| p.parse::<f64>().is_ok());
            let unit = if spectraverse && numbers_only { " eV" } else { "" };
            self.values.insert("collision_energy_1".to_string(), format!("{prefix}{}{unit}", parts.join(", ")));
        }
    }

    pub fn get(&self, key: &str) -> Option<&String> {
        self.values.get(key)
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// Renames the fields to FragHub keys and stores them in `target`.
    /// `keep` says whether a FragHub key is one of the keys to keep.
    /// If several fields give the same key, the first one in the file wins.
    pub fn map_into<F: Fn(&str) -> bool>(
        mut self,
        keys_dict: &HashMap<String, String>,
        keep: F,
        target: &mut HashMap<String, String>,
    ) {
        if !self.synons.is_empty() && keys_dict.contains_key("synon") {
            let all = self.synons.join(crate::globals_vars::INTERNAL_LIST_SEP);
            target.insert(crate::globals_vars::ALL_SYNONS_KEY.to_string(), all);
        }
        if self.values.contains_key("collision_energy_1") {
            self.merge_numbered_collision_energies();
        }
        // FragHub keys filled by this spectrum (to replace only a value that came from it)
        let mut filled: std::collections::HashSet<String> = std::collections::HashSet::new();
        // File name from the original database: the spectrum's FILENAME field, otherwise the first filled synonym
        let mut original_filename = self.source_filename.take();
        // Library identifiers read separately (see library_spectrum_id)
        let usi = self.values.get("usi").cloned();
        let title = self.values.get("title").cloned();
        for key in self.order {
            if let (Some(mapped), Some(value)) = (keys_dict.get(&key), self.values.remove(&key)) {
                if mapped == "FILENAME" && key != "filename" {
                    if original_filename.is_none() && !is_empty_value(&value) {
                        original_filename = Some(value.trim().to_string());
                    }
                    continue;
                }
                if mapped == crate::globals_vars::INSTRUMENT_HINTS_KEY || mapped == crate::globals_vars::IN_SILICO_HINTS_KEY {
                    // Hints about the instrument or the in silico origin: all kept, joined end to end
                    if keep(mapped) && !is_empty_value(&value) {
                        let e = target.entry(mapped.clone()).or_default();
                        if !e.is_empty() { e.push(' '); }
                        e.push_str(value.trim());
                    }
                    continue;
                }
                if mapped == "FILENAME" {
                    // Reader's field: input file name
                    target.insert(crate::globals_vars::INPUT_FILENAME_KEY.to_string(), value.clone());
                }
                if keep(mapped) {
                    let value = keep_unit_from_key(&key, value);
                    match target.get(mapped) {
                        None => {
                            target.insert(mapped.clone(), value);
                            filled.insert(mapped.clone());
                        }
                        // First field empty or "N/A": replaced by a real value from a following field
                        Some(old) if filled.contains(mapped) && is_empty_value(old) && !is_empty_value(&value) => {
                            target.insert(mapped.clone(), value);
                        }
                        // INCHIKEY: a synonym shaped like an InChIKey takes precedence over a value that is not
                        // (GNPS JSON: INCHI_AUX, filled with an InChI followed by the adduct, before InChIKey_smiles)
                        Some(old) if mapped == "INCHIKEY" && filled.contains(mapped)
                            && !is_inchikey(old) && is_inchikey(&value) => {
                            target.insert(mapped.clone(), value);
                        }
                        // COLLISIONENERGY: a value with digits takes precedence over a value without any digit
                        // (MoNA / HMDB: "collision energy level: high" before "collision energy voltage: 40")
                        Some(old) if mapped == "COLLISIONENERGY" && filled.contains(mapped)
                            && !has_digit(old) && has_digit(&value) => {
                            target.insert(mapped.clone(), value);
                        }
                        Some(_) => {}
                    }
                }
            }
        }
        if let Some(original) = original_filename {
            target.insert("FILENAME".to_string(), original);
        }
        if keep("SPECTRUMID") {
            let current = target.get("SPECTRUMID").map(|s| s.trim().to_string()).unwrap_or_default();
            let numbered = !current.is_empty() && current.chars().all(|c| c.is_ascii_digit());
            if is_empty_value(&current) || numbered {
                if let Some(id) = library_spectrum_id(usi.as_deref().filter(|_| numbered), title.as_deref()) {
                    target.insert("SPECTRUMID".to_string(), id);
                }
            }
        }
    }
}

/// Identifier of the spectrum in its library, when SPECTRUMID is missing or is only a sequence number:
/// - USI of a single spectrum, when SPECTRUMID is only a number (MSnLib 2025: SPECTRUMID=1 and
///   USI "mzspec:MSV000094528:20250828_targetmol_hts_np_pos_ms2:1", the spectrum in the library).
///   Without SPECTRUMID (MSnLib 2024), the USI points to the raw scans the spectrum comes from (a list for a
///   merged spectrum), not to the library spectrum: ignored;
/// - Spectraverse TITLE ("SPECTRAVERSE0000000001"). Elsewhere, TITLE is free text: ignored.
fn library_spectrum_id(usi: Option<&str>, title: Option<&str>) -> Option<String> {
    if let Some(u) = usi.map(str::trim) {
        if u.starts_with("mzspec:") && !u.contains(',') && !u.contains('[') && !u.contains(char::is_whitespace) {
            return Some(u.to_string());
        }
    }
    if let Some(t) = title.map(str::trim) {
        if t.len() > "SPECTRAVERSE".len() && t.starts_with("SPECTRAVERSE") && t["SPECTRAVERSE".len()..].chars().all(|c| c.is_ascii_digit()) {
            return Some(t.to_string());
        }
    }
    None
}

/// Fields put by the reader at the top of each spectrum: a field with the same name in the file is ignored.
const READER_KEYS: &[&str] = &["filename", "filehash"];

/// Empty value or written "empty" (N/A, nan, unknown, 0...): same rule as normalize_empties.
/// Value shaped like an InChIKey (surrounding quotes and spaces ignored).
fn has_digit(v: &str) -> bool {
    v.chars().any(|c| c.is_ascii_digit())
}

/// Value shaped like an InChI ("InChI=1S/..." or "InChI=1/..."), surrounding quotes and spaces ignored.
fn is_inchi(v: &str) -> bool {
    let v = v.trim().trim_matches('"').trim();
    v.starts_with("InChI=1S/") || v.starts_with("InChI=1/")
}

fn is_inchikey(v: &str) -> bool {
    crate::globals_vars::INCHIKEY_FULL_PATTERN.is_match(v.trim().trim_matches('"').trim())
}

fn is_empty_value(v: &str) -> bool {
    crate::globals_vars::EMPTY_PATTERN.is_match(v.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys() -> HashMap<String, String> {
        [("instrument_type", "INSTRUMENTTYPE"), ("source_instrument", "INSTRUMENTTYPE"),
         ("synon", "SYNON"), ("name", "NAME"), ("inconnu_hors_liste", "HORS_LISTE")]
            .iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    fn map(fields: &[(&str, &str)]) -> HashMap<String, String> {
        let mut raw = RawMetadata::default();
        for (k, v) in fields {
            raw.insert(k.to_string(), v.to_string());
        }
        let mut out = HashMap::new();
        raw.map_into(&keys(), |k| k != "HORS_LISTE", &mut out);
        out
    }

    #[test]
    fn valid_inchikey_preferred_over_a_value_that_is_not_one() {
        // GNPS JSON: INCHI_AUX (linked to INCHIKEY) contains an InChI, InChIKey_smiles comes after
        let k: HashMap<String, String> = [("inchi_aux", "INCHIKEY"), ("inchikey_smiles", "INCHIKEY"), ("inchikey_inchi", "INCHIKEY")]
            .iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let mut raw = RawMetadata::default();
        raw.insert("inchi_aux".into(), "\"InChI=1S/C10H13N5O5/c11-8 [M-H]-\"".into());
        raw.insert("inchikey_smiles".into(), "NYHBQMYGNKIUIF-UHFFFAOYSA-N".into());
        raw.insert("inchikey_inchi".into(), "AAAAAAAAAAAAAA-UHFFFAOYSA-N".into());
        let mut out = HashMap::new();
        raw.map_into(&k, |_| true, &mut out);
        // The first valid InChIKey wins, not the next one
        assert_eq!(out["INCHIKEY"], "NYHBQMYGNKIUIF-UHFFFAOYSA-N");
        // A valid InChIKey given first is not replaced
        let mut raw = RawMetadata::default();
        raw.insert("inchikey_smiles".into(), "NYHBQMYGNKIUIF-UHFFFAOYSA-N".into());
        raw.insert("inchikey_inchi".into(), "AAAAAAAAAAAAAA-UHFFFAOYSA-N".into());
        let mut out = HashMap::new();
        raw.map_into(&k, |_| true, &mut out);
        assert_eq!(out["INCHIKEY"], "NYHBQMYGNKIUIF-UHFFFAOYSA-N");
    }

    #[test]
    fn numeric_energy_preferred_over_a_text_level() {
        // MoNA (HMDB): "collision energy level" (low / med / high) and "collision energy voltage"
        let k: HashMap<String, String> = [("collision energy level", "COLLISIONENERGY"), ("collision energy voltage", "COLLISIONENERGY")]
            .iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let mut raw = RawMetadata::default();
        raw.insert("collision energy level".into(), "high".into());
        raw.insert("collision energy voltage".into(), "40".into());
        let mut out = HashMap::new();
        raw.map_into(&k, |_| true, &mut out);
        assert_eq!(out["COLLISIONENERGY"], "40");
        // Level alone: kept
        let mut raw = RawMetadata::default();
        raw.insert("collision energy level".into(), "low".into());
        let mut out = HashMap::new();
        raw.map_into(&k, |_| true, &mut out);
        assert_eq!(out["COLLISIONENERGY"], "low");
    }

    #[test]
    fn rtinseconds_keeps_its_unit() {
        let mut k = keys();
        k.insert("rtinseconds".into(), "RT".into());
        k.insert("retentiontime".into(), "RT".into());
        let mut raw = RawMetadata::default();
        raw.insert("rtinseconds".into(), "70.99".into());
        let mut out = HashMap::new();
        raw.map_into(&k, |_| true, &mut out);
        assert_eq!(out["RT"], "70.99 s");
        // Other time fields: bare number unchanged (minutes by default)
        let mut raw = RawMetadata::default();
        raw.insert("retentiontime".into(), "5.2".into());
        let mut out = HashMap::new();
        raw.map_into(&k, |_| true, &mut out);
        assert_eq!(out["RT"], "5.2");
        // Empty or non-numeric value: unchanged
        assert_eq!(keep_unit_from_key("rtinseconds", "".into()), "");
        assert_eq!(keep_unit_from_key("rtinseconds", "NaN".into()), "NaN");
        assert_eq!(keep_unit_from_key("rtinseconds", " 12,5 ".into()), "12,5 s");
    }

    #[test]
    fn first_field_in_file_wins() {
        let a = map(&[("instrument_type", "Orbitrap"), ("source_instrument", "Orbitrap ID-X")]);
        assert_eq!(a["INSTRUMENTTYPE"], "Orbitrap");
        let b = map(&[("source_instrument", "Orbitrap ID-X"), ("instrument_type", "Orbitrap")]);
        assert_eq!(b["INSTRUMENTTYPE"], "Orbitrap ID-X");
    }

    #[test]
    fn same_field_repeated_last_value_wins_as_before() {
        let a = map(&[("synon", "premier"), ("name", "x"), ("synon", "dernier")]);
        assert_eq!(a["SYNON"], "dernier");
        assert_eq!(a["NAME"], "x");
    }

    #[test]
    fn all_synon_lines_kept_in_internal_key() {
        let a = map(&[("synon", "$:07 In-Silico-Spectrum"), ("name", "x"), ("synon", "$:00in-source")]);
        assert_eq!(a["SYNON"], "$:00in-source");
        let sep = crate::globals_vars::INTERNAL_LIST_SEP;
        assert_eq!(a[crate::globals_vars::ALL_SYNONS_KEY], format!("$:07 In-Silico-Spectrum{sep}$:00in-source"));
        // Without a Synon line: no internal key
        assert!(!map(&[("name", "x")]).contains_key(crate::globals_vars::ALL_SYNONS_KEY));
    }

    #[test]
    fn same_result_on_every_call() {
        // Previously, this case depended on the HashMap's random ordering: it is repeated to make sure.
        for _ in 0..200 {
            let a = map(&[("instrument_type", "Orbitrap"), ("name", "x"), ("source_instrument", "Orbitrap ID-X")]);
            assert_eq!(a["INSTRUMENTTYPE"], "Orbitrap");
        }
    }

    #[test]
    fn empty_first_field_replaced_by_filled_synonym() {
        // GNPS JSON: INCHI_AUX ("N/A") then InChIKey_smiles, both -> INCHIKEY
        let mut k = keys();
        k.insert("inchi_aux".into(), "INCHIKEY".into());
        k.insert("inchikey_smiles".into(), "INCHIKEY".into());
        let run = |fields: &[(&str, &str)]| {
            let mut raw = RawMetadata::default();
            for (a, b) in fields { raw.insert(a.to_string(), b.to_string()); }
            let mut out = HashMap::new();
            raw.map_into(&k, |_| true, &mut out);
            out
        };
        assert_eq!(run(&[("inchi_aux", "N/A"), ("inchikey_smiles", "IYDKWWDUBYWQGF-NNAZGLEUSA-N")])["INCHIKEY"],
                   "IYDKWWDUBYWQGF-NNAZGLEUSA-N");
        assert_eq!(run(&[("inchi_aux", ""), ("inchikey_smiles", "AAA")])["INCHIKEY"], "AAA");
        // First field filled: it wins, as before
        assert_eq!(run(&[("inchi_aux", "CGZK"), ("inchikey_smiles", "AUTRE")])["INCHIKEY"], "CGZK");
        // Both empty: the first one stays (no real value)
        assert_eq!(run(&[("inchi_aux", "N/A"), ("inchikey_smiles", "nan")])["INCHIKEY"], "N/A");
    }

    #[test]
    fn filename_from_original_database_input_file_kept_internally() {
        let mut k = keys();
        k.insert("filename".into(), "FILENAME".into());
        k.insert("source_file".into(), "FILENAME".into());
        k.insert("filehash".into(), "FILEHASH".into());
        let input = crate::globals_vars::INPUT_FILENAME_KEY;
        let run = |fields: &[(&str, &str)]| {
            let mut raw = RawMetadata::default();
            for (a, b) in fields { raw.insert(a.to_string(), b.to_string()); }
            let mut out = HashMap::new();
            raw.map_into(&k, |_| true, &mut out);
            out
        };
        // FILENAME field in the spectrum (MSnLib / GNPS MGF): original name; input file kept internally
        let out = run(&[("filename", "entree.mgf"), ("filehash", "h"), ("name", "x"), ("filename", "acquisition.mzML"), ("filehash", "autre")]);
        assert_eq!(out["FILENAME"], "acquisition.mzML");
        assert_eq!(out[input], "entree.mgf");
        assert_eq!(out["FILEHASH"], "h");
        // Synonym (GNPS JSON source_file)
        let out = run(&[("filename", "ALL_GNPS.json"), ("source_file", "130618_Ger_Jenia.mgf")]);
        assert_eq!(out["FILENAME"], "130618_Ger_Jenia.mgf");
        assert_eq!(out[input], "ALL_GNPS.json");
        // Spectrum field empty or "N/A": input file name
        let out = run(&[("filename", "entree.mgf"), ("filename", "N/A"), ("source_file", "")]);
        assert_eq!(out["FILENAME"], "entree.mgf");
        // No original name: input file name
        let out = run(&[("filename", "entree.msp"), ("name", "x")]);
        assert_eq!(out["FILENAME"], "entree.msp");
        assert_eq!(out[input], "entree.msp");
    }

    #[test]
    fn fallback_value_does_not_replace_original() {
        let mut raw = RawMetadata::default();
        raw.insert("smiles".into(), "CO/N=C".into());
        raw.insert_if_absent("smiles".into(), "O=C(O)".into());
        raw.insert_if_absent("inchi".into(), "InChI=1S/X".into());
        raw.insert("formula".into(), "N/A".into());
        raw.insert_if_absent("formula".into(), "C16H16".into());
        assert_eq!(raw.get("smiles").unwrap(), "CO/N=C");
        assert_eq!(raw.get("inchi").unwrap(), "InChI=1S/X");
        assert_eq!(raw.get("formula").unwrap(), "C16H16");
    }

    #[test]
    fn valid_inchi_not_replaced_by_a_value_that_is_not_one() {
        let mut raw = RawMetadata::default();
        raw.insert("inchi".into(), "InChI=1S/C2H6O/c1-2-3/h3H,2H2,1H3".into());
        raw.insert("inchi".into(), "1".into());
        assert_eq!(raw.get("inchi").unwrap(), "InChI=1S/C2H6O/c1-2-3/h3H,2H2,1H3");
        // A non-InChI value stays replaceable, and a valid InChI replaces a valid InChI (unchanged)
        raw.insert("smiles".into(), "N/A".into());
        raw.insert("smiles".into(), "CCO".into());
        assert_eq!(raw.get("smiles").unwrap(), "CCO");
        raw.insert("inchi".into(), "InChI=1/CH4/h1H4".into());
        assert_eq!(raw.get("inchi").unwrap(), "InChI=1/CH4/h1H4");
    }

    #[test]
    fn numbered_collision_energies_merged() {
        let mut k = keys();
        k.insert("collision_energy_1".into(), "COLLISIONENERGY".into());
        let run = |fields: &[(&str, &str)]| {
            let mut raw = RawMetadata::default();
            for (a, b) in fields { raw.insert(a.to_string(), b.to_string()); }
            let mut out = HashMap::new();
            raw.map_into(&k, |_| true, &mut out);
            out.get("COLLISIONENERGY").cloned().unwrap_or_default()
        };
        assert_eq!(run(&[("collision_energy_1", "11.326204"), ("collision_energy_2", "nan"), ("collision_energy_3", "nan")]), "11.326204");
        // Fields 1, 2, 3: steps; fields 1 and 2: ramp; other combination: neutral list
        assert_eq!(run(&[("collision_energy_1", "5.36"), ("collision_energy_2", "8.04"), ("collision_energy_3", "10.72")]), "Stepped 5.36, 8.04, 10.72");
        assert_eq!(run(&[("collision_energy_1", "20.0"), ("collision_energy_2", "40.0"), ("collision_energy_3", "nan")]), "Ramp 20.0, 40.0");
        assert_eq!(run(&[("collision_energy_1", "20.0"), ("collision_energy_2", "nan"), ("collision_energy_3", "40.0")]), "20.0, 40.0");
        // Certain Spectraverse: eV unit added
        let sv = |e1: &str, e2: &str| run(&[("title", "SPECTRAVERSE0000000001"), ("collision_energy_1", e1), ("collision_energy_2", e2),
                                              ("collision_energy_3", "nan"), ("normalized_collision_energy_1", "20.0")]);
        assert_eq!(sv("11.326204", "nan"), "11.326204 eV");
        assert_eq!(sv("20.0", "40.0"), "Ramp 20.0, 40.0 eV");
        // Not certain: other title, or no normalized energy: no unit
        assert_eq!(run(&[("title", "Spectrum 12"), ("collision_energy_1", "20.0"), ("normalized_collision_energy_1", "20.0")]), "20.0");
        assert_eq!(run(&[("title", "SPECTRAVERSE0000000001"), ("collision_energy_1", "20.0")]), "20.0");
        assert_eq!(run(&[("title", "SPECTRAVERSE_test"), ("collision_energy_1", "20.0"), ("normalized_collision_energy_1", "20.0")]), "20.0");
        assert_eq!(run(&[("collision_energy_1", "nan"), ("collision_energy_2", "nan")]), "nan");
    }

    #[test]
    fn library_identifier_usi_or_spectraverse_title() {
        let mut k = keys();
        k.insert("spectrumid".into(), "SPECTRUMID".into());
        k.insert("title".into(), "TITLE".into());
        let run = |fields: &[(&str, &str)]| {
            let mut raw = RawMetadata::default();
            for (a, b) in fields { raw.insert(a.to_string(), b.to_string()); }
            let mut out = HashMap::new();
            raw.map_into(&k, |m| m != "TITLE", &mut out);
            out.get("SPECTRUMID").cloned().unwrap_or_default()
        };
        // MSnLib 2025: SPECTRUMID is only a number, the USI identifies the spectrum
        assert_eq!(run(&[("spectrumid", "1"), ("usi", "mzspec:MSV000094528:20250828_targetmol_hts_np_pos_ms2:1")]),
                   "mzspec:MSV000094528:20250828_targetmol_hts_np_pos_ms2:1");
        // MSnLib 2024: USI of the raw scans (list or single), without SPECTRUMID: no identifier
        assert_eq!(run(&[("usi", "[mzspec:MSV1:a:176, mzspec:MSV1:a:177]")]), "");
        assert_eq!(run(&[("usi", "mzspec:MSV1:a_id_MSn_negative:146")]), "");
        // Spectraverse
        assert_eq!(run(&[("title", "SPECTRAVERSE0000000001")]), "SPECTRAVERSE0000000001");
        // Free TITLE: ignored
        assert_eq!(run(&[("title", "File: run1.raw Scan 123")]), "");
        // Real identifier already present (GNPS): kept
        assert_eq!(run(&[("spectrumid", "CCMSLIB00000001547"), ("usi", "mzspec:GNPS:GNPS-LIBRARY:accession:CCMSLIB00000001547")]),
                   "CCMSLIB00000001547");
    }

    #[test]
    fn instrument_hints_joined_end_to_end() {
        let mut k = keys();
        k.insert("mass analyzer".into(), "INSTRUMENT_HINTS".into());
        k.insert("chromatography type".into(), "INSTRUMENT_HINTS".into());
        let mut raw = RawMetadata::default();
        raw.insert("chromatography type".into(), "LC".into());
        raw.insert("mass analyzer".into(), "Triple_Quad".into());
        let mut out = HashMap::new();
        raw.map_into(&k, |_| true, &mut out);
        assert_eq!(out["INSTRUMENT_HINTS"], "LC Triple_Quad");
    }

    #[test]
    fn unlisted_keys_ignored() {
        let a = map(&[("inconnu_hors_liste", "v"), ("champ_sans_correspondance", "w")]);
        assert!(a.is_empty());
    }
}
