// src/normalizer/normalize_name.rs
use std::collections::HashMap;
use once_cell::sync::Lazy;
use regex::Regex;

// Collision energy written as text: a number, or a range / list of numbers ("10-30", "20/40", "15,30"),
// followed by the unit (eV, V, NCE); several joined by "+" ("10-30V+20V").
const NUM: &str = r"\d+(?:[.,]\d+)?";
fn range() -> String { format!(r"{NUM}(?:\s*(?:-|–|to|/|,)\s*{NUM})*") }
fn with_unit() -> String {
    let one = format!(r"{}\s*(?:eV|V|NCE)\b", range());
    format!(r"{one}(?:\s*\+\s*{one})*")
}

/// Energy at the end of the name (GNPS, Metaboanalyst): "TYRAMINE - 20.0 eV", "LIPOAMIDE - 50.0 eV M+H",
/// "Hydroxybenzaldehyde 20eV M-H", "Asperterrol(10-30V+20V)", "Preterramide C(10-30V+35V) M+Na", "… 40 NCE".
/// The unit is mandatory; an adduct may follow (it stays in the name for the adduct reading).
static NAME_TRAILING_ENERGY: Lazy<Regex> = Lazy::new(|| Regex::new(&format!(
    r"(?i)^(?P<head>.*?\S)(?:\s*-\s+|\s+|\s*\()(?P<e>{})\)?(?P<tail>\s+\[?\d*M[+-][^\s]*)?\s*$", with_unit())).unwrap());

/// MS-DIAL name piece (separated by ";") that is only an energy: "CE30", "CE 20V", "CE12.5", "30eV".
static ENERGY_PIECE: Lazy<Regex> = Lazy::new(|| Regex::new(&format!(
    r"(?i)^(?:CE\s*[:=]?\s*(?P<a>{}(?:\s*(?:eV|V|NCE)\b)?)|(?P<b>{}))$", range(), with_unit())).unwrap());

/// Energy in a comment (mostly MassBank): only unambiguous spellings.
static COMMENT_ENERGY: Lazy<Vec<Regex>> = Lazy::new(|| {
    let value = format!(r"(?:ramp\s*)?{}(?:\s*(?:eV|V|NCE)\b)?", range());
    vec![
        // MassBank: "PROCESSING averaging of repeated ion fragments at 30.0 NCE within 5 ppm window" (or "merged")
        Regex::new(&format!(r"(?i)\brepeated ion fragments at\s+(?P<e>{NUM}\s*(?:NCE|eV|V))\b")).unwrap(),
        // "CollisionEnergy:102040", "collision energy: 40 eV", "collisionenergy=90" (not "collision energy 2=81")
        Regex::new(&format!(r"(?i)\bcollision[\s_-]?energy\s*[:=]\s*(?P<e>{value})")).unwrap(),
        // "CE:10 V", "CE:Ramp 5-60 V"
        Regex::new(&format!(r"(?i)(?:^|[^\w])CE\s*[:=]\s*(?P<e>{value})")).unwrap(),
    ]
});

/// Note of the GNPS multiplexed synthesis libraries at the end of the name:
/// "Acetyl-L-Carnitine_palmitic-acid (known isomers: 0; isobaric peaks: 1)".
static NAME_ISOMERS_NOTE: Lazy<Regex> = Lazy::new(|| Regex::new(
    r"(?i)^(?P<head>.*?\S)\s*\((?P<note>(?:known isomers|isobaric peaks)[^()]*)\)\s*$").unwrap());

fn is_empty(v: &str) -> bool {
    crate::globals_vars::EMPTY_PATTERN.is_match(v)
}

/// GC / EI spectrum: an energy in eV written in the name or the comment is the ionization energy there
/// (70 eV), not a collision energy: nothing is read.
fn is_gc(metadata_dict: &HashMap<String, String>) -> bool {
    let get = |k: &str| metadata_dict.get(k).map(|s| s.as_str()).unwrap_or("");
    crate::globals_vars::is_gc_spectrum(get("FILENAME"), get("INSTRUMENTTYPE"))
}

/// Removes from the name what is not the molecule name, without losing the information.
///
/// - GNPS sometimes writes the collision energy in the name: "Cholic acid CollisionEnergy:102040". It is
///   removed from the name and put into COLLISIONENERGY if that field is empty (as written: its
///   formatting is handled separately). Before, only the GNPS JSON did this; in MSP and MGF, it stayed in the name.
/// - MS-DIAL (MSMS-Public) sometimes writes the collision energy and the InChIKey at the end of the name, separated by ";":
///   "Piperine; CE0; MXXWOMGUGJBKIW-YPCIICBESA-N" -> "Piperine", "Betaine; CE30; CE10; KWIU…-N" -> "Betaine"
///   (energies "30, 10" put into COLLISIONENERGY if it is empty; "CE0" is taken as is, "CE0").
///   Only the last pieces that are exactly an InChIKey or an energy ("CE30", "CE 20V", "30eV") are
///   removed: two names separated by ";" ("Isosaxalin; Heraclenol") stay as they are, and the first piece
///   is always kept. An energy in the middle ("Sucrose; AIF; 30eV; MS2Dec") is read, the name stays as is.
/// - GNPS multiplexed synthesis libraries: "A_B (known isomers: 0; isobaric peaks: 1)" -> "A_B", the note
///   being appended to COMMENT. It describes the annotation of this spectrum (structure chosen among N isomers),
///   not the molecule: it must not go into the name (nor into the internal database, which reuses the names).
/// - GNPS / Metaboanalyst: energy with its unit at the end of the name ("TYRAMINE - 20.0 eV",
///   "LIPOAMIDE - 50.0 eV M+H" -> "LIPOAMIDE M+H", "Asperterrol(10-30V+20V)" -> "Asperterrol"). Not for a
///   GC / EI spectrum (70 eV = ionization energy).
pub fn clean_name_suffixes(mut metadata_dict: HashMap<String, String>) -> HashMap<String, String> {
    let Some(name) = metadata_dict.get("NAME").cloned() else { return metadata_dict };
    let gc = is_gc(&metadata_dict);
    let mut energies: Vec<String> = Vec::new();
    let mut name_out = name.clone();
    if let Some(c) = NAME_ISOMERS_NOTE.captures(&name) {
        let note = c["note"].trim().to_string();
        name_out = c["head"].trim_end().to_string();
        let comment = metadata_dict.get("COMMENT").map(|s| s.trim().to_string()).unwrap_or_default();
        let comment = if is_empty(&comment) { note } else { format!("{comment}; {note}") };
        metadata_dict.insert("COMMENT".to_string(), comment);
    }
    let probe = name_out.clone();
    if let Some(caps) = crate::globals_vars::GNPS_COLLISION_ENERGY_EXTRACT_PATTERN.captures(&probe) {
        if let Some(e) = caps.get(1) {
            let real = crate::globals_vars::GNPS_COLLISION_ENERGY_EXTRACT_PATTERN.replace(&probe, " ").trim().to_string();
            if !real.is_empty() {
                energies.push(e.as_str().trim().to_string());
                name_out = real;
            }
        }
    }
    let (mut cleaned, ce) = strip_suffixes(&name_out);
    energies.extend(ce);
    if energies.is_empty() && !gc {
        if let Some(c) = NAME_TRAILING_ENERGY.captures(&cleaned) {
            let head = c["head"].trim_end();
            // "…; CE 20V" is an MS-DIAL piece (already handled), not an energy attached to the name
            if !head.to_uppercase().ends_with("CE") {
                energies.push(c["e"].trim().to_string());
                let tail = c.name("tail").map(|t| t.as_str().trim()).unwrap_or("");
                cleaned = if tail.is_empty() { head.to_string() } else { format!("{head} {tail}") };
            }
        }
    }
    if energies.is_empty() {
        energies.extend(middle_energies(&cleaned));
    }
    if cleaned != name {
        metadata_dict.insert("NAME".to_string(), cleaned);
    }
    let current = metadata_dict.get("COLLISIONENERGY").map(|s| s.trim().to_string()).unwrap_or_default();
    let energies: Vec<String> = energies.into_iter().filter(|e| !is_empty(e)).collect();
    if !energies.is_empty() && is_empty(&current) {
        metadata_dict.insert("COLLISIONENERGY".to_string(), energies.join(", "));
    }
    metadata_dict
}

/// Empty collision energy: read from the comment, only when written unambiguously
/// ("averaging of repeated ion fragments at 30.0 NCE", "CollisionEnergy:102040", "CE:Ramp 5-60 V"), as it is
/// written. The comment is not modified. Not for a GC / EI spectrum.
pub fn collision_energy_from_comment(mut metadata_dict: HashMap<String, String>) -> HashMap<String, String> {
    let current = metadata_dict.get("COLLISIONENERGY").map(|s| s.trim().to_string()).unwrap_or_default();
    if !is_empty(&current) || is_gc(&metadata_dict) {
        return metadata_dict;
    }
    let Some(comment) = metadata_dict.get("COMMENT").cloned() else { return metadata_dict };
    for rx in COMMENT_ENERGY.iter() {
        if let Some(e) = rx.captures(&comment).and_then(|c| c.name("e").map(|m| m.as_str().trim().to_string())) {
            if !is_empty(&e) {
                metadata_dict.insert("COLLISIONENERGY".to_string(), e);
                break;
            }
        }
    }
    metadata_dict
}

/// Energy of a name piece ("CE30" -> "30", "CE 20V" -> "20V", "30eV" -> "30eV"), or None.
/// "CE0" is kept as written ("CE0"): "0" alone would be taken for an empty value, whereas
/// MS-DIAL really means a zero energy (low-energy channel of AIF).
fn piece_energy(s: &str) -> Option<String> {
    let s = s.trim();
    let c = ENERGY_PIECE.captures(s)?;
    let e = c.name("a").or_else(|| c.name("b")).map(|m| m.as_str().trim().to_string())?;
    Some(if c.name("a").is_some() && is_empty(&e) { s.to_string() } else { e })
}

/// Name without its last InChIKey / energy pieces; energies found, in name order.
fn strip_suffixes(name: &str) -> (String, Vec<String>) {
    let mut end = name.trim_end();
    let mut energies = Vec::new();
    while let Some(cut) = end.rfind(';') {
        let last = end[cut + 1..].trim();
        let head = end[..cut].trim_end();
        let energy = piece_energy(last);
        if head.is_empty() || !(is_inchikey(last) || energy.is_some()) {
            break;
        }
        if let Some(e) = energy {
            energies.insert(0, e);
        }
        end = head;
    }
    let out = if end.len() == name.trim_end().len() { name.to_string() } else { end.to_string() };
    (out, energies)
}

/// Energies written in a middle piece of the name ("Sucrose; AIF; 30eV; MS2Dec"), first piece excluded.
fn middle_energies(name: &str) -> Vec<String> {
    name.split(';').skip(1).filter_map(piece_energy).collect()
}

fn is_inchikey(s: &str) -> bool {
    crate::globals_vars::INCHIKEY_FULL_PATTERN.is_match(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(n: &str) -> String {
        let mut m = HashMap::new();
        m.insert("NAME".to_string(), n.to_string());
        clean_name_suffixes(m)["NAME"].clone()
    }

    fn name_ce(n: &str, ce: &str) -> (String, String) {
        let mut m = HashMap::new();
        m.insert("NAME".to_string(), n.to_string());
        m.insert("COLLISIONENERGY".to_string(), ce.to_string());
        let m = clean_name_suffixes(m);
        (m["NAME"].clone(), m["COLLISIONENERGY"].clone())
    }

    #[test]
    fn known_isomers_note_moved_from_name_to_comment() {
        // GNPS, multiplexed synthesis libraries (CCMSLIB00017390183, CCMSLIB00017390599)
        let mut m = HashMap::new();
        m.insert("NAME".to_string(), "Acetyl-L-Carnitine_eicosanoic-acid (known isomers: 0; isobaric peaks: 1)".to_string());
        let m = clean_name_suffixes(m);
        assert_eq!(m["NAME"], "Acetyl-L-Carnitine_eicosanoic-acid");
        assert_eq!(m["COMMENT"], "known isomers: 0; isobaric peaks: 1");
        // Comment already filled: note appended; "isobaric peaks in run" too
        let mut m = HashMap::new();
        m.insert("NAME".to_string(), "Serotonin_acetoacetamide (known isomers: 0; isobaric peaks in run: 2)".to_string());
        m.insert("COMMENT".to_string(), "autre".to_string());
        let m = clean_name_suffixes(m);
        assert_eq!(m["NAME"], "Serotonin_acetoacetamide");
        assert_eq!(m["COMMENT"], "autre; known isomers: 0; isobaric peaks in run: 2");
        // Ordinary parenthesis at the end of the name: unchanged, comment not created
        let mut m = HashMap::new();
        m.insert("NAME".to_string(), "Quercetin (aglycone)".to_string());
        let m = clean_name_suffixes(m);
        assert_eq!(m["NAME"], "Quercetin (aglycone)");
        assert!(!m.contains_key("COMMENT"));
    }

    #[test]
    fn name_energy_kept_for_all_formats() {
        // GNPS (same rule as before in JSON, now also in MSP and MGF)
        assert_eq!(name_ce("Cholic acid CollisionEnergy:102040", ""), ("Cholic acid".into(), "102040".into()));
        assert_eq!(name_ce("Cholic acid CollisionEnergy:102040", "35"), ("Cholic acid".into(), "35".into()));
        // MS-DIAL: energies at the end of the name
        assert_eq!(name_ce("Betaine; CE30; CE10; KWIUHFFTVRNATP-UHFFFAOYSA-N", ""), ("Betaine".into(), "30, 10".into()));
        // "CE0" taken as is; a written "empty" field (0) is replaced by a real value
        assert_eq!(name_ce("Piperine; CE0; MXXWOMGUGJBKIW-YPCIICBESA-N", ""), ("Piperine".into(), "CE0".into()));
        assert_eq!(name_ce("Truc; CE20", "0"), ("Truc".into(), "20".into()));
    }

    #[test]
    fn energy_and_inchikey_removed_from_name() {
        // Real names from MSMS-Public (MS-DIAL)
        assert_eq!(name("Piperine; CE0; MXXWOMGUGJBKIW-YPCIICBESA-N"), "Piperine");
        assert_eq!(name("Betaine; CE30; CE10; KWIUHFFTVRNATP-UHFFFAOYSA-N"), "Betaine");
        assert_eq!(name("Truc; MXXWOMGUGJBKIW-YPCIICBESA-N"), "Truc");
        assert_eq!(name("Truc; CE12.5"), "Truc");
    }

    #[test]
    fn other_names_unchanged() {
        assert_eq!(name("Isosaxalin; Heraclenol"), "Isosaxalin; Heraclenol");
        assert_eq!(name("Chrysin"), "Chrysin");
        assert_eq!(name("PC 34:1; CE"), "PC 34:1; CE");
        assert_eq!(name("Acide; CEtone"), "Acide; CEtone");
        // The name is never emptied
        assert_eq!(name("MXXWOMGUGJBKIW-YPCIICBESA-N"), "MXXWOMGUGJBKIW-YPCIICBESA-N");
        assert_eq!(name("CE10; MXXWOMGUGJBKIW-YPCIICBESA-N"), "CE10");
    }

    fn name_ce_meta(n: &str, extra: &[(&str, &str)]) -> (String, String) {
        let mut m = HashMap::new();
        m.insert("NAME".to_string(), n.to_string());
        for (k, v) in extra { m.insert(k.to_string(), v.to_string()); }
        let m = clean_name_suffixes(m);
        (m["NAME"].clone(), m.get("COLLISIONENERGY").cloned().unwrap_or_default())
    }

    #[test]
    fn energy_with_unit_at_end_of_name() {
        // GNPS / Metaboanalyst (real names from the sample)
        assert_eq!(name_ce("TYRAMINE - 20.0 eV", ""), ("TYRAMINE".into(), "20.0 eV".into()));
        assert_eq!(name_ce("LIPOAMIDE - 50.0 eV M+H", ""), ("LIPOAMIDE M+H".into(), "50.0 eV".into()));
        assert_eq!(name_ce("4-Hydroxybenzaldehyde 20eV M-H", ""), ("4-Hydroxybenzaldehyde M-H".into(), "20eV".into()));
        assert_eq!(name_ce("(-)-Citramalic acid 60eV", ""), ("(-)-Citramalic acid".into(), "60eV".into()));
        assert_eq!(name_ce("Asperterrol(10-30V+20V)", ""), ("Asperterrol".into(), "10-30V+20V".into()));
        assert_eq!(name_ce("Preterramide C(10-30V+35V) M+Na", ""), ("Preterramide C M+Na".into(), "10-30V+35V".into()));
        assert_eq!(name_ce("N-methyl-indole-3-carboxamide 40 NCE", ""), ("N-methyl-indole-3-carboxamide".into(), "40 NCE".into()));
        // Energy already known: kept, the name is cleaned anyway
        assert_eq!(name_ce("TYRAMINE - 20.0 eV", "35"), ("TYRAMINE".into(), "35".into()));
        // GC / EI spectrum: nothing is read (ionization energy)
        assert_eq!(name_ce_meta("Toluene 70eV", &[("INSTRUMENTTYPE", "GC-EI-TOF")]), ("Toluene 70eV".into(), "".into()));
    }

    #[test]
    fn ms_dial_energy_with_space_or_unit() {
        assert_eq!(name_ce("PC 16:0/16:0; [M+NH4]+; CE 20V", ""), ("PC 16:0/16:0; [M+NH4]+".into(), "20V".into()));
        assert_eq!(name_ce("Truc; 30eV", ""), ("Truc".into(), "30eV".into()));
        // In the middle of the name: read, the name stays as is; CE0 taken as is
        assert_eq!(name_ce("Sucrose; AIF; 30eV; MS2Dec", ""), ("Sucrose; AIF; 30eV; MS2Dec".into(), "30eV".into()));
        assert_eq!(name_ce("Cyanocobalamin; AIF; CE0; MS2Dec", ""), ("Cyanocobalamin; AIF; CE0; MS2Dec".into(), "CE0".into()));
    }

    #[test]
    fn names_without_energy_unchanged() {
        // No unit: not an energy
        assert_eq!(name_ce("Compound 20", ""), ("Compound 20".into(), "".into()));
        assert_eq!(name_ce("PC 34:1", ""), ("PC 34:1".into(), "".into()));
        assert_eq!(name_ce("Vitamin D3", ""), ("Vitamin D3".into(), "".into()));
        assert_eq!(name_ce("CE 14:1", ""), ("CE 14:1".into(), "".into()));
        // The name is never emptied
        assert_eq!(name_ce("20 eV", ""), ("20 eV".into(), "".into()));
    }

    fn from_comment(comment: &str, ce: &str, extra: &[(&str, &str)]) -> String {
        let mut m = HashMap::new();
        m.insert("COMMENT".to_string(), comment.to_string());
        m.insert("COLLISIONENERGY".to_string(), ce.to_string());
        for (k, v) in extra { m.insert(k.to_string(), v.to_string()); }
        collision_energy_from_comment(m)["COLLISIONENERGY"].clone()
    }

    #[test]
    fn energy_read_from_the_comment() {
        // MassBank RIKEN (real comments)
        assert_eq!(from_comment("DB#=MSBNK-ISAS_Dortmund-IA000095; origin=MassBank; PROCESSING averaging of repeated ion fragments at 30.0 NCE within 5 ppm window [MS, MS:1000575, mean of spectra, ]", "", &[]), "30.0 NCE");
        assert_eq!(from_comment("merged repeated ion fragments at 30.0 eV within 5 ppm window", "", &[]), "30.0 eV");
        assert_eq!(from_comment("C11H12N2O2; tryptophan CollisionEnergy:102040; Ranking 1", "", &[]), "102040");
        assert_eq!(from_comment("LC-ESI-QTOF; MS2; CE:Ramp 5-60 V; [M-H]-", "", &[]), "Ramp 5-60 V");
        assert_eq!(from_comment("\"collisiontype=hcd\" \"collisionenergy=90\"", "", &[]), "90");
        // Energy already known, other number, or GC spectrum: nothing
        assert_eq!(from_comment("merged repeated ion fragments at 30.0 NCE", "20", &[]), "20");
        assert_eq!(from_comment("\"collision energy 2=81.0731\"", "", &[]), "");
        assert_eq!(from_comment("CE:10 V", "", &[("INSTRUMENTTYPE", "GC-EI-TOF")]), "");
    }

}
