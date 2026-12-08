// src/globals_vars.rs

use once_cell::sync::Lazy;
use regex::Regex;

/// Regular expressions compiled only once for the whole program.
///
/// For a Python developer: If you use `re.match()` or compile a regex inside
/// a Python loop, it slows everything down. Here, `Lazy` is used to compile each Regex 
/// on the very first call, then they are kept in RAM. It is one of the secrets of the 
/// outstanding performance of this native parser.

// =================================================== REGEX PATTERN ====================================================

// ============ Parsors regex ============

pub static IS_ADDUCT_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)m\]?(\-|\+)").unwrap());

pub static METADATA_STRIP_VALUE_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r#"^"|"$"#).unwrap());

pub static METADATA_FIELDS_NAME_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[\W_]+|[\W_]+$").unwrap());

// After "=", only spaces or tabs (before: \s*, which also crossed the end of line: an empty field
// "KEY=" took the next line as its value, and that next field was lost).
pub static METADATA_PATTERN_MGF: Lazy<Regex> = Lazy::new(|| Regex::new(r"([^:\n]*?)=[ \t]*([^\n]*)(?:\n|$)").unwrap());

pub static METADATA_PATTERN_MSP: Lazy<Regex> = Lazy::new(|| Regex::new(r"([^:]*):(?: )?([^\n]*)(?:\n|$)").unwrap());

pub static COMPUTED_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)computed").unwrap());

pub static COMMENT_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)comment.*").unwrap());

/// A peak of an MSP or MGF list: m/z (group 1 or 2), then intensity (group 3). Read with `peak_pairs`.
/// - Group 1: m/z written with a point (or integer). This is the original pattern, unchanged.
/// - Group 2: m/z written with a decimal comma ("56,0495 20"). The intensity must then follow on the same
///   line, after a space, a tab or ":". Before, the comma was only accepted in the intensity:
///   no peak of these spectra was read, and they were deleted ("peaks list is empty").
pub static PEAK_LIST_SPLIT_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?:^|\n)(?:(-?\d+\.?\d*(?:[Ee][+-]?\d+)?)(?:\s+|:)|(-?\d+,\d+(?:[Ee][+-]?\d+)?)(?:[ \t]+|:))(-?\d+[.,]?\d*(?:[Ee][+-]?\d+)?)").unwrap());

/// Peaks of an MSP or MGF list: (m/z, intensity) pairs as written (decimal comma included).
pub fn peak_pairs<'t>(text: &'t str) -> impl Iterator<Item = (&'t str, &'t str)> + 't {
    PEAK_LIST_SPLIT_PATTERN.captures_iter(text).filter_map(|c| {
        let mz = c.get(1).or_else(|| c.get(2))?;
        Some((mz.as_str(), c.get(3)?.as_str()))
    })
}

pub static PEAK_LIST_JSON_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(-?\d+\.?\d*(?:[Ee][+-]?\d+)?)(?:\s+|:|,|, )(-?\d+[.,]?\d*(?:[Ee][+-]?\d+)?)").unwrap());

pub static SUB_FIELDS_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r#"(\S+?)="([^"]*)"|"(\w+?)=([^"]*)"|"([^"]*?)=([^"]*)"|(\S+?)=(\d+(?:[.,]\d*)?)|(\S+?)=(.*?)(?:;|\n|$)"#).unwrap());

// Fixed version (Greedy, identical to Python): For MGF (Same thing, [\s\S]* and the = are put back)
pub static METADATA_PEAK_LIST_SPLIT_PATTERN_MGF: Lazy<Regex> = Lazy::new(|| Regex::new(r"([\s\S]*=.*[0-9]*\n)((?:(?:-?\d+[.,]?\d*(?:[Ee][+-]?\d+)?)(?:\s+|:)(?:-?\d+[.,]?\d*(?:[Ee][+-]?\d+)?).*(?:\n|$))*)").unwrap());

// Fixed version (Greedy, identical to Python): For MSP ([\s\S]* is put back at the start and (?s) is removed)
pub static METADATA_PEAK_LIST_SPLIT_PATTERN_MSP: Lazy<Regex> = Lazy::new(|| Regex::new(r"([\s\S]*:.*[0-9]*\n)((?:(?:-?\d+[.,]?\d*(?:[Ee][+-]?\d+)?)(?:\s+|:)(?:-?\d+[.,]?\d*(?:[Ee][+-]?\d+)?).*(?:\n|$))*)").unwrap());

// ======================================

// ===== normalizers regex pattern ======

pub static INDIGO_SMILES_CORRECTION_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"\|[\s\S]*").unwrap());

pub static SUB_SIGN_END_ADDUCT_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(\-|\+)$").unwrap());

pub static SUB_ADDUCT_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"\(|\)|(.*\[)|(\]([\d\+\-\*]*)?)").unwrap());

pub static FLOAT_CHECK_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(-?\d+[.,]?\d*(?:[Ee][+-]?\d+)?)").unwrap());

pub static MS_LEVEL_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)(?:ms)?(\d)").unwrap());

pub static IONMODE_POS_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^p|^\+|^pos").unwrap());

pub static IONMODE_NEG_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^n|^\-|^neg").unwrap());

// Word positive / negative elsewhere in the text (e.g. "ESI Positive"), used if the start of the text says nothing
pub static IONMODE_POS_WORD_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\bpos(?:itive)?\b").unwrap());

pub static IONMODE_NEG_WORD_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\bneg(?:ative)?\b").unwrap());

// Charge written after the "]" of an adduct: "+", "2-", "--", "+*"…
pub static ADDUCT_CHARGE_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(?:\d*[+\-]+|[+\-]+\d*)\*?$").unwrap());

// Internal keys: never written to the outputs (CSV, JSON, MSP and deletion files use
// fixed column lists), like the TREE_* keys of the instrument tree.
/// All the "Synon:" lines of a spectrum (the SYNON field keeps only the last one): used for in silico detection.
pub const ALL_SYNONS_KEY: &str = "ALL_SYNONS";
/// Source databases of a spectrum kept by deduplication, when its duplicates came from other databases (UpSet report).
pub const ALL_DATABASE_NAMES_KEY: &str = "ALL_DATABASE_NAMES";
/// Separator of the internal lists above (control character, absent from the files).
pub const INTERNAL_LIST_SEP: &str = "\u{1f}";
/// Name of the input file read by FragHub. FILENAME, on the other hand, keeps the file name of the source database
/// when the spectrum gives one (MSnLib MGF "FILENAME=…mzML", GNPS MGF "FILENAME=…mgf", GNPS JSON
/// "source_file"...), otherwise the input file name. The rules that recognize a file by its
/// name (GC spectra "_GC", in silico libraries...) read this one: see input_filename().
pub const INPUT_FILENAME_KEY: &str = "INPUT_FILENAME";
/// Internal key (never written): other fields describing the instrument, concatenated
/// (key_to_convert.csv: mass analyzer, chromatography type, sample introduction, source introduction).
/// Read by normalize_instruments_and_resolution to recognize the instrument, then removed.
pub const INSTRUMENT_HINTS_KEY: &str = "INSTRUMENT_HINTS";
/// Internal key (never written): fields that may say a spectrum is in silico without being kept,
/// concatenated (key_to_convert.csv: origin, analytical method and its misspelled variants in MoNA;
/// MoNA JSON: tags, library and other compound names, see json_parser.rs).
/// Read by normalize_predicted with the strong pattern only (IN_SILICO_STRONG_PATTERN), then removed.
pub const IN_SILICO_HINTS_KEY: &str = "IN_SILICO_HINTS";

/// Input file name of a spectrum (INPUT_FILENAME), or FILENAME if missing.
pub fn input_filename(metadata: &std::collections::HashMap<String, String>) -> &str {
    metadata.get(INPUT_FILENAME_KEY).or_else(|| metadata.get("FILENAME")).map(|s| s.as_str()).unwrap_or("")
}

// Optional "InChI=" prefix (including doubled, e.g. "InChI=InChI=1S/...", seen in MoNA), replaced by a single "InChI=".
pub static REPAIR_INCHI_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^\s*(?:inchi=)*").unwrap());

// Match inchi: the value must START with "InChI=1S/..." or "1S/..." (missing prefix).
// Anchored at the start: a SMILES cannot start with a digit, and a stereo SMILES
// containing "/C/" is no longer confused with an InChI.
pub static INCHI_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^\s*(?:InChI=)*1S?/\S+").unwrap());
/// Complete InChI alone: version, formula layer (letters, digits, dots), then layers without spaces.
/// "InChI=1S/C10H13N5O5/c... [M-H]-" (InChI followed by an adduct, GNPS INCHI_AUX) does not pass.
pub static INCHI_STRICT_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^\s*(?:InChI=)?1S?/[A-Z0-9.]+(?:/\S*)*\s*$").unwrap());

// Match smiles
pub static SMILES_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)[^J][a-z0-9@+\-\[\]\(\)\\/%=#$]{6,}").unwrap());

// Match full inchikey (XXXXXXXXXXXXXX-YYYYYYYYYY-Z) or short one (14 upper-case letters), WHOLE value only.
// Anchored on both sides: a SMILES containing 14 consecutive letters (C14+ alkyl chain) is no longer recognized.
// To be used only on the INCHIKEY field itself (a short form alone stays ambiguous, e.g. tetradecane "CCCCCCCCCCCCCC").
pub static INCHIKEY_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\s*(?:(?i:[A-Z]{14}-[A-Z]{10}-[A-Z])|[A-Z]{14})\s*$").unwrap());

// Match full inchikey only. Used to detect an InChIKey stored in ANOTHER field (SMILES, INCHI),
// where the short form would be indistinguishable from a pure-carbon SMILES.
pub static INCHIKEY_FULL_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^\s*[A-Z]{14}-[A-Z]{10}-[A-Z]\s*$").unwrap());

// Terms that flag a predicted (in silico) spectrum. Tested on COMMENT (after removing the phrasings
// of IN_SILICO_EXCLUDE_PATTERN), and on FILENAME + NAME.
// (Old term "Annotation\.level\.3" removed: it recognized nothing, and at MassBank "Annotation level-3"
//  denotes the identification confidence of an experimental spectrum.)
//
// Tools that GENERATE spectra (CFM-ID, QCEIMS, NEIMS, MassFormer, ICEBERG, SCARF, 3DMolMS, GRAFF-MS, FraGNNet) and
// in silico libraries (ISDB, LipidBlast): recognized as whole words ("_" and "-" count as separators, for
// "UNPD_ISDB_R_p01.mgf"), otherwise "ISDB" would be found in the middle of InChIKeys (e.g. "...-GOSISDBHSA-N").
// ICEBERG and SCARF: upper case only (otherwise "iceberg lettuce" in a compound name).
// Deliberately ABSENT: SIRIUS, MS-FINDER, MetFrag, MAGMa, CSI:FingerID. These are IDENTIFICATION tools, mentioned
// in the comments of experimental spectra (MassBank "PROPOSED_COMPOUND SIRIUS", MoNA "MSFinder used to
// identify", GNPS "sirius atomic difference").
pub static IN_SILICO_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(&format!(
    r"(?i)in.silico|insilico|predicted|theoretical|{}", IN_SILICO_TOOLS
)).unwrap());

// A version number attached to the name is accepted ("LipidBlast2022_006705", MoNA identifier; "CFMID4");
// an attached letter is not (before: neither letter nor digit).
const IN_SILICO_TOOLS: &str =
    r"(?:^|[^a-z0-9])(?:cfm.?id|qce?ims|qcxms|neims|massformer|3dmolms|graff.?ms|fragnnet|isdb|lipidblast|(?-i:ICEBERG|SCARF))(?:[^a-z]|$)";

// Phrasings that contain "predicted" or "theoretical" without saying that the SPECTRUM is predicted:
// removed from the text before the test (the Rust regex engine has no "unless followed by").
// - "predicted rt rp=…", "predicted rt hilic=…", "predicted retention time", "predicted RI", "predicted CCS" (MoNA)
// - "predicted molecular formula SIRIUS" (GNPS)
// - "Annotation Predicted", "origin=MassBank; Predicted": predicted peak annotation (MassBank)
// - "theoretical m/z …, mass diff … (… ppm)": theoretical m/z of an annotation (MoNA)
// - IDENTIFICATION clauses of a measured spectrum, which mention the tools used to propose a compound:
//   "PROPOSED_COMPOUND CFM-ID:MsfinderDB 1", "PROPOSED_MF SIRIUS5_Zodiac", "Proposed by SIRIUS5_Confidence",
//   "Supported by CFM-ID:MsfinderDB (Ranking 1), MS-FINDER:…", "Similarity by SIMILARITY:GNPS" (MassBank),
//   "annotation=MS-FINDER ver 3" (MoNA), "identified trough in silico generated spectrum" (MoNA, in NAME).
//   Removed up to the next ";" (or quote / parenthesis): CFM-ID is still recognized when it describes the origin of the spectrum.
pub static IN_SILICO_EXCLUDE_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(
    r#"(?i)predicted\s+(?:rt|retention|ri\b|ccs|collision.cross.section|molecular\s+formula|formula)|annotation\s+predicted|origin=massbank;\s*predicted|theoretical\s+(?:m/z|mz|mass|exact\s+mass|precursor)|proposed_(?:compound|mf)\s+[^;"]*|(?:proposed|supported|similarity)\s+by\s+[^;")]*|annotation\s*=\s*[^;"]*|identified\s+(?:through|trough|thru|via|by|using|with)\s+(?:an?\s+)?in.silico"#
).unwrap());

// Unambiguous markers, also searched in INSTRUMENTTYPE (e.g. LipidBlast: "in-silico QTOF").
// Not "predicted" nor "theoretical" in this field: too ambiguous.
// Prediction tool names are also searched there (MoNA: "Instrument_type: QCEIMS").
pub static IN_SILICO_STRONG_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(&format!(
    r"(?i)in.silico|insilico|{}", IN_SILICO_TOOLS
)).unwrap());

// Retention time + unit. LONG units are tested before short ones: otherwise "12 ms" was read as
// "12 m" (minutes). A number without unit does not match: it stays as is (minutes by default).
pub static RETENTION_TIME_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)(-?\d+[.,]?\d*(?:[Ee][+-]?\d+)?)(?:\W)?(milliseconds|millisecond|ms|minutes|minute|min|m|seconds|second|sec|s)(?:\W)?").unwrap());

// Optimized regex to capture the ionization modes with word boundary detection (\b)
pub static IONIZATION_MODE_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\b(APCI|ACPI|APPI|EI|ESI|FAB|MALDI)\b").unwrap());

pub static EMPTY_PATTERN: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)^(?:(?:CCS:( .*)?)|(?:\$:00in-source( .*)?)|(?:0( .*)?)|(?:0\.0( .*)?)|(?:)|(?:na( .*)?)|(?:n/a( .*)?)|(?:nan( .*)?)|(?:unknown( .*)?)|(?:unknow( .*)?)|(?:none( .*)?)|(?:\?( .*)?)|(?:unk( .*)?)|(?:x( .*)?))$").unwrap()
});

// =====================================

// ======================================================================================================================
// VARIABLES ADDED ON THE RUST SIDE (Did not exist in globals_vars.py)
// ======================================================================================================================

// GC spectrum (or EI, electron ionization, nominal mass and no adduct): "GC" or "EI" as WHOLE WORDS
// in the instrument type ("GC-EI-TOF", "EI-B", "EI-EBEB", "GC-APCI-QTOF"…).
/// NEGATIVE chemical ionization (GC-NCI, ECNI...): negative ions, exception to the "GC = positive" rule.
pub static NEGATIVE_CI_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(
    r"(?i)\b(?:NCI|ECNI|NICI|ENCI)\b|negative[\s_-]*(?:ion[\s_-]*)?chemical[\s_-]*ionization|electron[\s_-]*capture[\s_-]*(?:negative[\s_-]*)?ionization"
).unwrap());

pub static GC_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\b(?:GC|EI)\b").unwrap());

/// SINGLE rule "is this spectrum GC?", used everywhere (adduct normalization, adduct check,
/// precursor m/z test, mass correction, final sorting):
/// - the file name contains "_GC" (README convention for a file containing only GC), or
/// - the instrument type contains "GC" or "EI" as whole words.
/// Before, each step had its own rule: the final sorting filed "EI-B" as GC, but the adduct check did not
/// recognize it and deleted these spectra (without adduct); the "_GC" suffix was not seen everywhere.
pub fn is_gc_spectrum(filename: &str, instrument_type: &str) -> bool {
    filename.contains("_GC") || GC_PATTERN.is_match(instrument_type)
}

/// Word "DI" (direct injection, without chromatography) in an instrument type: "DI-ESI-QTOF", "DI-PTR-TOF".
pub static DI_TYPE_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)(?:^|[^A-Za-z0-9])DI(?:[^A-Za-z0-9]|$)").unwrap());

/// Direct injection written in the instrument fields (INSTRUMENT, INSTRUMENTTYPE, IONIZATION, hints):
/// "Flow-injection QqQ/MS" (MSMS-Public, GNPS), "direct infusion", "infusion", "FIA".
pub static DIRECT_INJECTION_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(
    r"(?i)\bdirect[\s_-]*(?:infusion|injection|inlet|introduction|insertion)\b|\bflow[\s_-]*injection\b|\binfusion\b|\bFIA\b"
).unwrap());

/// Direct injection written in COMMENT: only unambiguous sentences ("The sample was injected by direct
/// infusion.", "analyzed by direct infusion method", MassBank "Flow Injection").
pub static DIRECT_INJECTION_COMMENT_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(
    r"(?i)\bdirect[\s_-]*(?:infusion|injection|inlet|insertion)\b|\bflow[\s_-]*injection\b|\b(?:injected|introduced|infused|analy[sz]ed)\s+by\s+(?:direct\s+)?infusion\b"
).unwrap());

/// MassIVE dataset ("MSV000094528") read from the DATASET_ID field (key_to_convert.csv: dataset_id, stored
/// in INSTRUMENT_HINTS): MSnLib library, acquired by flow injection without a column (Brungs et al. 2025), although
/// its files say so nowhere. Not in COMMENT: MassBank mentions MassIVE datasets acquired by LC there.
pub static MASSIVE_DATASET_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\bMSV\d+\b").unwrap());

/// SINGLE rule "is this spectrum direct injection (DI)?", for sorting the libraries (DI separate in the
/// report, written into the LC files: Libraries::output_tables):
/// the instrument type contains the word DI (added by the instrument normalization), and the spectrum is not
/// GC (the GC rule comes first). For the rest of the processing, a DI spectrum follows the LC rules.
pub fn is_di_spectrum(filename: &str, instrument_type: &str) -> bool {
    !is_gc_spectrum(filename, instrument_type) && DI_TYPE_PATTERN.is_match(instrument_type)
}

// Regex to extract the Collision Energy from Compound_Name (e.g. GNPS, supports 20-30, 102040/13334, 10 20 30)
pub static GNPS_COLLISION_ENERGY_EXTRACT_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)(?:\W|_)*collision[-\s_]?energy[\s:=]*(\d+(?:[\s.,\-/]+\d+)*\s*(?:eV|V)?)(?:\W|_)*").unwrap());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_name_rules_on_the_input_file() {
        // FILENAME = file of the source database; the "_GC" suffix is read on the input file
        let mut m = std::collections::HashMap::new();
        m.insert("FILENAME".to_string(), "acquisition.mzML".to_string());
        m.insert(INPUT_FILENAME_KEY.to_string(), "GMD_MSP_GC.msp".to_string());
        assert_eq!(input_filename(&m), "GMD_MSP_GC.msp");
        assert!(is_gc_spectrum(input_filename(&m), ""));
        // Without internal key (hand-built spectrum, tests): FILENAME
        m.remove(INPUT_FILENAME_KEY);
        assert_eq!(input_filename(&m), "acquisition.mzML");
    }

    #[test]
    fn di_recognized_by_instrument_type() {
        assert!(is_di_spectrum("x.msp", "DI-ESI-QTOF"));
        assert!(is_di_spectrum("x.msp", "DI-PTR-TOF"));
        assert!(is_di_spectrum("x.msp", "di-esi-qTof"));
        assert!(!is_di_spectrum("x.msp", "LC-ESI-QTOF"));
        assert!(!is_di_spectrum("x.msp", "ESI-DIA")); // DIA (acquisition) is not DI
        assert!(!is_di_spectrum("lib_GC.msp", "DI-EI-B")); // GC first
        assert!(!is_di_spectrum("x.msp", "DI-EI-B"));
        assert!(DIRECT_INJECTION_PATTERN.is_match("Flow-injection QqQ/MS"));
        assert!(DIRECT_INJECTION_PATTERN.is_match("direct infusion"));
        assert!(!DIRECT_INJECTION_PATTERN.is_match("LC-ESI-QTOF"));
        assert!(DIRECT_INJECTION_COMMENT_PATTERN.is_match("origin=MassBank; The sample was injected by direct infusion.;"));
        assert!(DIRECT_INJECTION_COMMENT_PATTERN.is_match("Sample was analyzed by direct infusion method."));
        assert!(DIRECT_INJECTION_COMMENT_PATTERN.is_match("HBM4EU; Flow Injection"));
        assert!(!DIRECT_INJECTION_COMMENT_PATTERN.is_match("insulin infusion study"));
        assert!(MASSIVE_DATASET_PATTERN.is_match("MSV000094528"));
        assert!(MASSIVE_DATASET_PATTERN.is_match("Orbitrap MSV000094528"));
        assert!(!MASSIVE_DATASET_PATTERN.is_match("MSVX"));
    }

    #[test]
    fn gc_recognized_by_instrument_type_or_file_name() {
        for it in ["GC-EI-TOF", "GC-APCI-QTOF", "EI-B", "EI-EBEB", "EI-QTOF", "GC-HRMS", "gc-ei-q", "GC"] {
            assert!(is_gc_spectrum("a.msp", it), "{it}");
        }
        assert!(is_gc_spectrum("GMD_20111121_MDN35_ALK_MSP_GC.msp", "")); // _GC suffix from the README
        for it in ["LC-ESI-QTOF", "Q-TOF", "Orbitrap", "ESI-ITFT", "HEIDELBERG", "GCMS", "LC-ESI-QQ", ""] {
            assert!(!is_gc_spectrum("a.msp", it), "{it}");
        }
    }
}
