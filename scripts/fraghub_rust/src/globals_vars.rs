// src/globals_vars.rs

use once_cell::sync::Lazy;
use regex::Regex;

/// Expressions régulières compilées une seule fois pour tout le programme.
///
/// Pour un développeur Python : Si vous utilisez `re.match()` ou compilez une regex à l'intérieur
/// d'une boucle Python, cela ralentit tout. Ici, on utilise `Lazy` pour compiler chaque Regex 
/// au tout premier appel, puis on les garde en RAM. C'est l'un des secrets des 
/// performances exceptionnelles de ce parseur natif.

// =================================================== REGEX PATTERN ====================================================

// ============ Parsors regex ============

pub static IS_ADDUCT_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)m\]?(\-|\+)").unwrap());

pub static METADATA_STRIP_VALUE_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r#"^"|"$"#).unwrap());

pub static METADATA_FIELDS_NAME_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[\W_]+|[\W_]+$").unwrap());

// Après « = », seulement des espaces ou tabulations (avant : \s*, qui passait aussi la fin de ligne : un champ
// vide "KEY=" prenait la ligne suivante comme valeur, et ce champ suivant était perdu).
pub static METADATA_PATTERN_MGF: Lazy<Regex> = Lazy::new(|| Regex::new(r"([^:\n]*?)=[ \t]*([^\n]*)(?:\n|$)").unwrap());

pub static METADATA_PATTERN_MSP: Lazy<Regex> = Lazy::new(|| Regex::new(r"([^:]*):(?: )?([^\n]*)(?:\n|$)").unwrap());

pub static COMPUTED_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)computed").unwrap());

pub static COMMENT_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)comment.*").unwrap());

/// Un pic d'une liste MSP ou MGF : m/z (groupe 1 ou 2), puis intensité (groupe 3). Lire avec `peak_pairs`.
/// - Groupe 1 : m/z écrit avec un point (ou entier). C'est le motif d'origine, inchangé.
/// - Groupe 2 : m/z écrit avec une virgule décimale (« 56,0495 20 »). L'intensité doit alors suivre sur la même
///   ligne, après un espace, une tabulation ou « : ». Avant, la virgule n'était acceptée que dans l'intensité :
///   aucun pic de ces spectres n'était lu, et ils étaient supprimés (« peaks list is empty »).
pub static PEAK_LIST_SPLIT_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?:^|\n)(?:(-?\d+\.?\d*(?:[Ee][+-]?\d+)?)(?:\s+|:)|(-?\d+,\d+(?:[Ee][+-]?\d+)?)(?:[ \t]+|:))(-?\d+[.,]?\d*(?:[Ee][+-]?\d+)?)").unwrap());

/// Pics d'une liste MSP ou MGF : couples (m/z, intensité) tels qu'ils sont écrits (virgule décimale comprise).
pub fn peak_pairs<'t>(text: &'t str) -> impl Iterator<Item = (&'t str, &'t str)> + 't {
    PEAK_LIST_SPLIT_PATTERN.captures_iter(text).filter_map(|c| {
        let mz = c.get(1).or_else(|| c.get(2))?;
        Some((mz.as_str(), c.get(3)?.as_str()))
    })
}

pub static PEAK_LIST_JSON_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(-?\d+\.?\d*(?:[Ee][+-]?\d+)?)(?:\s+|:|,|, )(-?\d+[.,]?\d*(?:[Ee][+-]?\d+)?)").unwrap());

pub static SUB_FIELDS_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r#"(\S+?)="([^"]*)"|"(\w+?)=([^"]*)"|"([^"]*?)=([^"]*)"|(\S+?)=(\d+(?:[.,]\d*)?)|(\S+?)=(.*?)(?:;|\n|$)"#).unwrap());

// Version corrigée (Greedy, identique à Python) : Pour le MGF (Même chose, on remet [\s\S]* et le =)
pub static METADATA_PEAK_LIST_SPLIT_PATTERN_MGF: Lazy<Regex> = Lazy::new(|| Regex::new(r"([\s\S]*=.*[0-9]*\n)((?:(?:-?\d+[.,]?\d*(?:[Ee][+-]?\d+)?)(?:\s+|:)(?:-?\d+[.,]?\d*(?:[Ee][+-]?\d+)?).*(?:\n|$))*)").unwrap());

// Version corrigée (Greedy, identique à Python) : Pour le MSP (On remet [\s\S]* au début et on supprime (?s))
pub static METADATA_PEAK_LIST_SPLIT_PATTERN_MSP: Lazy<Regex> = Lazy::new(|| Regex::new(r"([\s\S]*:.*[0-9]*\n)((?:(?:-?\d+[.,]?\d*(?:[Ee][+-]?\d+)?)(?:\s+|:)(?:-?\d+[.,]?\d*(?:[Ee][+-]?\d+)?).*(?:\n|$))*)").unwrap());

// ======================================

// ===== normalizers regex pattern ======

pub static INDIGO_SMILES_CORRECTION_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"\|[\s\S]*").unwrap());

pub static SUB_SIGNE_END_ADDUCT_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(\-|\+)$").unwrap());

pub static SUB_ADDUCT_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"\(|\)|(.*\[)|(\]([\d\+\-\*]*)?)").unwrap());

pub static FLOAT_CHECK_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(-?\d+[.,]?\d*(?:[Ee][+-]?\d+)?)").unwrap());

pub static MS_LEVEL_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)(?:ms)?(\d)").unwrap());

pub static IONMODE_POS_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^p|^\+|^pos").unwrap());

pub static IONMODE_NEG_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^n|^\-|^neg").unwrap());

// Mot positive / negative ailleurs dans le texte (ex. "ESI Positive"), utilisé si le début du texte ne dit rien
pub static IONMODE_POS_WORD_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\bpos(?:itive)?\b").unwrap());

pub static IONMODE_NEG_WORD_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\bneg(?:ative)?\b").unwrap());

// Charge écrite après le "]" d'un adduit : "+", "2-", "--", "+*"…
pub static ADDUCT_CHARGE_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(?:\d*[+\-]+|[+\-]+\d*)\*?$").unwrap());

// Clés internes : jamais écrites dans les sorties (CSV, JSON, MSP et fichiers de suppression utilisent
// des listes de colonnes fixes), comme les clés TREE_* de l'arbre des instruments.
/// Toutes les lignes "Synon:" d'un spectre (le champ SYNON ne garde que la dernière) : sert à la détection in silico.
pub const ALL_SYNONS_KEY: &str = "ALL_SYNONS";
/// Bases d'origine d'un spectre gardé par le dédoublonnage, quand ses doublons venaient d'autres bases (rapport UpSet).
pub const ALL_DATABASE_NAMES_KEY: &str = "ALL_DATABASE_NAMES";
/// Séparateur des listes internes ci-dessus (caractère de contrôle, absent des fichiers).
pub const INTERNAL_LIST_SEP: &str = "\u{1f}";
/// Nom du fichier d'entrée lu par FragHub. FILENAME, lui, garde le nom du fichier de la base d'origine
/// quand le spectre en donne un (MGF MSnLib "FILENAME=…mzML", MGF GNPS "FILENAME=…mgf", GNPS JSON
/// "source_file"...), sinon le nom du fichier d'entrée. Les règles qui reconnaissent un fichier à son
/// nom (spectres GC "_GC", bibliothèques in silico...) lisent celui-ci : voir input_filename().
pub const INPUT_FILENAME_KEY: &str = "INPUT_FILENAME";
/// Clé interne (jamais écrite) : autres champs qui décrivent l'instrument, réunis bout à bout
/// (key_to_convert.csv : mass analyzer, chromatography type, sample introduction, source introduction).
/// Lue par normalize_instruments_and_resolution pour reconnaître l'instrument, puis retirée.
pub const INSTRUMENT_HINTS_KEY: &str = "INSTRUMENT_HINTS";
/// Clé interne (jamais écrite) : champs qui peuvent dire qu'un spectre est in silico sans être gardés,
/// réunis bout à bout (key_to_convert.csv : origin, analytical method et ses variantes mal saisies dans MoNA ;
/// JSON MoNA : tags, bibliothèque et autres noms du composé, voir json_parser.rs).
/// Lue par normalize_predicted avec le motif fort seulement (IN_SILICO_STRONG_PATTERN), puis retirée.
pub const IN_SILICO_HINTS_KEY: &str = "IN_SILICO_HINTS";

/// Nom du fichier d'entrée d'un spectre (INPUT_FILENAME), ou FILENAME s'il manque.
pub fn input_filename(metadata: &std::collections::HashMap<String, String>) -> &str {
    metadata.get(INPUT_FILENAME_KEY).or_else(|| metadata.get("FILENAME")).map(|s| s.as_str()).unwrap_or("")
}

// Préfixe "InChI=" éventuel (y compris doublé, ex. "InChI=InChI=1S/...", vu dans MoNA), remplacé par un seul "InChI=".
pub static REPAIR_INCHI_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^\s*(?:inchi=)*").unwrap());

// Match inchi : la valeur doit COMMENCER par "InChI=1S/..." ou "1S/..." (préfixe absent).
// Ancré au début : un SMILES ne peut pas commencer par un chiffre, et un SMILES stéréo
// contenant "/C/" n'est plus confondu avec un InChI.
pub static INCHI_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^\s*(?:InChI=)*1S?/\S+").unwrap());
/// InChI complet et seul : version, couche formule (lettres, chiffres, points), puis couches sans espace.
/// "InChI=1S/C10H13N5O5/c... [M-H]-" (InChI suivi d'un adduit, GNPS INCHI_AUX) ne passe pas.
pub static INCHI_STRICT_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^\s*(?:InChI=)?1S?/[A-Z0-9.]+(?:/\S*)*\s*$").unwrap());

// Match smiles
pub static SMILES_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)[^J][a-z0-9@+\-\[\]\(\)\\/%=#$]{6,}").unwrap());

// Match inchikey complet (XXXXXXXXXXXXXX-YYYYYYYYYY-Z) ou court (14 majuscules), valeur ENTIÈRE uniquement.
// Ancré des deux côtés : un SMILES contenant 14 lettres consécutives (chaîne alkyle C14+) n'est plus reconnu.
// À n'utiliser que sur le champ INCHIKEY lui-même (une forme courte seule reste ambiguë, ex. tétradécane "CCCCCCCCCCCCCC").
pub static INCHIKEY_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\s*(?:(?i:[A-Z]{14}-[A-Z]{10}-[A-Z])|[A-Z]{14})\s*$").unwrap());

// Match inchikey complet uniquement. Sert à détecter un InChIKey rangé dans un AUTRE champ (SMILES, INCHI),
// où la forme courte serait indiscernable d'un SMILES purement carboné.
pub static INCHIKEY_FULL_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^\s*[A-Z]{14}-[A-Z]{10}-[A-Z]\s*$").unwrap());

// Termes qui signalent un spectre prédit (in silico). Testés sur COMMENT (après retrait des formulations
// de IN_SILICO_EXCLUDE_PATTERN), et sur FILENAME + NAME.
// (Ancien terme "Annotation\.level\.3" retiré : il ne reconnaissait rien, et chez MassBank "Annotation level-3"
//  désigne la confiance de l'identification d'un spectre expérimental.)
//
// Outils qui GÉNÈRENT des spectres (CFM-ID, QCEIMS, NEIMS, MassFormer, ICEBERG, SCARF, 3DMolMS, GRAFF-MS, FraGNNet) et
// bibliothèques in silico (ISDB, LipidBlast) : reconnus en mots entiers ("_" et "-" comptent comme séparateurs, pour
// "UNPD_ISDB_R_p01.mgf"), sinon "ISDB" se trouverait au milieu d'InChIKeys (ex. "...-GOSISDBHSA-N").
// ICEBERG et SCARF : en majuscules seulement (sinon "iceberg lettuce" dans un nom de composé).
// Volontairement ABSENTS : SIRIUS, MS-FINDER, MetFrag, MAGMa, CSI:FingerID. Ce sont des outils d'IDENTIFICATION, cités
// dans les commentaires de spectres expérimentaux (MassBank "PROPOSED_COMPOUND SIRIUS", MoNA "MSFinder used to
// identify", GNPS "sirius atomic difference").
pub static IN_SILICO_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(&format!(
    r"(?i)in.silico|insilico|predicted|theoretical|{}", IN_SILICO_TOOLS
)).unwrap());

// Un numéro de version collé au nom est accepté ("LipidBlast2022_006705", identifiant MoNA ; "CFMID4") ;
// une lettre collée ne l'est pas (avant : ni lettre ni chiffre).
const IN_SILICO_TOOLS: &str =
    r"(?:^|[^a-z0-9])(?:cfm.?id|qce?ims|qcxms|neims|massformer|3dmolms|graff.?ms|fragnnet|isdb|lipidblast|(?-i:ICEBERG|SCARF))(?:[^a-z]|$)";

// Formulations qui contiennent "predicted" ou "theoretical" sans dire que le SPECTRE est prédit :
// retirées du texte avant le test (le moteur de regex de Rust n'a pas de "sauf si suivi de").
// - "predicted rt rp=…", "predicted rt hilic=…", "predicted retention time", "predicted RI", "predicted CCS" (MoNA)
// - "predicted molecular formula SIRIUS" (GNPS)
// - "Annotation Predicted", "origin=MassBank; Predicted" : annotation des pics prédite (MassBank)
// - "theoretical m/z …, mass diff … (… ppm)" : m/z théorique d'une annotation (MoNA)
// - clauses d'IDENTIFICATION d'un spectre mesuré, qui citent les outils utilisés pour proposer un composé :
//   "PROPOSED_COMPOUND CFM-ID:MsfinderDB 1", "PROPOSED_MF SIRIUS5_Zodiac", "Proposed by SIRIUS5_Confidence",
//   "Supported by CFM-ID:MsfinderDB (Ranking 1), MS-FINDER:…", "Similarity by SIMILARITY:GNPS" (MassBank),
//   "annotation=MS-FINDER ver 3" (MoNA), "identified trough in silico generated spectrum" (MoNA, dans NAME).
//   Retirées jusqu'au prochain ";" (ou guillemet / parenthèse) : CFM-ID reste reconnu quand il décrit l'origine du spectre.
pub static IN_SILICO_EXCLUDE_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(
    r#"(?i)predicted\s+(?:rt|retention|ri\b|ccs|collision.cross.section|molecular\s+formula|formula)|annotation\s+predicted|origin=massbank;\s*predicted|theoretical\s+(?:m/z|mz|mass|exact\s+mass|precursor)|proposed_(?:compound|mf)\s+[^;"]*|(?:proposed|supported|similarity)\s+by\s+[^;")]*|annotation\s*=\s*[^;"]*|identified\s+(?:through|trough|thru|via|by|using|with)\s+(?:an?\s+)?in.silico"#
).unwrap());

// Marqueurs sans ambiguïté, cherchés aussi dans INSTRUMENTTYPE (ex. LipidBlast : "in-silico QTOF").
// Pas "predicted" ni "theoretical" dans ce champ : trop ambigus.
// Les noms d'outils de prédiction y sont aussi cherchés (MoNA : "Instrument_type: QCEIMS").
pub static IN_SILICO_STRONG_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(&format!(
    r"(?i)in.silico|insilico|{}", IN_SILICO_TOOLS
)).unwrap());

// Temps de rétention + unité. Les unités LONGUES sont testées avant les courtes : sinon "12 ms" était lu comme
// "12 m" (minutes). Un nombre sans unité ne correspond pas : il reste tel quel (minutes par défaut).
pub static RETENTION_TIME_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)(-?\d+[.,]?\d*(?:[Ee][+-]?\d+)?)(?:\W)?(milliseconds|millisecond|ms|minutes|minute|min|m|seconds|second|sec|s)(?:\W)?").unwrap());

// Regex optimisée pour capturer les modes d'ionisation avec détection des limites de mots (\b)
pub static IONIZATION_MODE_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\b(APCI|ACPI|APPI|EI|ESI|FAB|MALDI)\b").unwrap());

pub static EMPTY_PATTERN: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)^(?:(?:CCS:( .*)?)|(?:\$:00in-source( .*)?)|(?:0( .*)?)|(?:0\.0( .*)?)|(?:)|(?:na( .*)?)|(?:n/a( .*)?)|(?:nan( .*)?)|(?:unknown( .*)?)|(?:unknow( .*)?)|(?:none( .*)?)|(?:\?( .*)?)|(?:unk( .*)?)|(?:x( .*)?))$").unwrap()
});

// =====================================

// ======================================================================================================================
// VARIABLES AJOUTÉES CÔTÉ RUST (N'existaient pas dans globals_vars.py)
// ======================================================================================================================

// Spectre GC (ou EI, ionisation électronique, en masse nominale et sans adduit) : "GC" ou "EI" en MOTS ENTIERS
// dans le type d'instrument ("GC-EI-TOF", "EI-B", "EI-EBEB", "GC-APCI-QTOF"…).
/// Ionisation chimique NÉGATIVE (GC-NCI, ECNI...) : ions négatifs, exception à la règle « GC = positif ».
pub static NEGATIVE_CI_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(
    r"(?i)\b(?:NCI|ECNI|NICI|ENCI)\b|negative[\s_-]*(?:ion[\s_-]*)?chemical[\s_-]*ionization|electron[\s_-]*capture[\s_-]*(?:negative[\s_-]*)?ionization"
).unwrap());

pub static GC_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\b(?:GC|EI)\b").unwrap());

/// Règle UNIQUE « ce spectre est-il GC ? », utilisée partout (normalisation de l'adduit, contrôle de l'adduit,
/// test du m/z précurseur, correction de masse, tri final) :
/// - le nom du fichier contient "_GC" (convention du README pour un fichier qui ne contient que du GC), ou
/// - le type d'instrument contient "GC" ou "EI" en mots entiers.
/// Avant, chaque étape avait sa règle : le tri final rangeait "EI-B" en GC, mais le contrôle de l'adduit ne le
/// reconnaissait pas et supprimait ces spectres (sans adduit) ; le suffixe "_GC" n'était pas vu partout.
pub fn is_gc_spectrum(filename: &str, instrument_type: &str) -> bool {
    filename.contains("_GC") || GC_PATTERN.is_match(instrument_type)
}

/// Mot « DI » (injection directe, sans chromatographie) dans un type d'instrument : « DI-ESI-QTOF », « DI-PTR-TOF ».
pub static DI_TYPE_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)(?:^|[^A-Za-z0-9])DI(?:[^A-Za-z0-9]|$)").unwrap());

/// Injection directe écrite dans les champs d'instrument (INSTRUMENT, INSTRUMENTTYPE, IONIZATION, indices) :
/// « Flow-injection QqQ/MS » (MSMS-Public, GNPS), « direct infusion », « infusion », « FIA ».
pub static DIRECT_INJECTION_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(
    r"(?i)\bdirect[\s_-]*(?:infusion|injection|inlet|introduction|insertion)\b|\bflow[\s_-]*injection\b|\binfusion\b|\bFIA\b"
).unwrap());

/// Injection directe écrite dans COMMENT : seulement des phrases sans ambiguïté (« The sample was injected by direct
/// infusion. », « analyzed by direct infusion method », « Flow Injection » de MassBank).
pub static DIRECT_INJECTION_COMMENT_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(
    r"(?i)\bdirect[\s_-]*(?:infusion|injection|inlet|insertion)\b|\bflow[\s_-]*injection\b|\b(?:injected|introduced|infused|analy[sz]ed)\s+by\s+(?:direct\s+)?infusion\b"
).unwrap());

/// Jeu de données MassIVE (« MSV000094528 ») lu dans le champ DATASET_ID (key_to_convert.csv : dataset_id, rangé
/// dans INSTRUMENT_HINTS) : bibliothèque MSnLib, acquise en flow injection sans colonne (Brungs et al. 2025), alors
/// que ses fichiers ne le disent nulle part. Pas dans COMMENT : MassBank y cite des jeux MassIVE faits en LC.
pub static MASSIVE_DATASET_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\bMSV\d+\b").unwrap());

/// Règle UNIQUE « ce spectre est-il en injection directe (DI) ? », pour le tri des bibliothèques (DI à part dans le
/// rapport, écrit dans les fichiers LC : Libraries::output_tables) :
/// le type d'instrument contient le mot DI (ajouté par la normalisation de l'instrument), et le spectre n'est pas
/// GC (la règle GC passe avant). Pour tout le reste du traitement, un spectre DI suit les règles du LC.
pub fn is_di_spectrum(filename: &str, instrument_type: &str) -> bool {
    !is_gc_spectrum(filename, instrument_type) && DI_TYPE_PATTERN.is_match(instrument_type)
}

// Regex pour extraire Collision Energy du Compound_Name (ex: GNPS, supporte 20-30, 102040/13334, 10 20 30)
pub static GNPS_COLLISION_ENERGY_EXTRACT_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)(?:\W|_)*collision[-\s_]?energy[\s:=]*(\d+(?:[\s.,\-/]+\d+)*\s*(?:eV|V)?)(?:\W|_)*").unwrap());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regles_de_nom_de_fichier_sur_le_fichier_d_entree() {
        // FILENAME = fichier de la base d'origine ; le suffixe "_GC" se lit sur le fichier d'entrée
        let mut m = std::collections::HashMap::new();
        m.insert("FILENAME".to_string(), "acquisition.mzML".to_string());
        m.insert(INPUT_FILENAME_KEY.to_string(), "GMD_MSP_GC.msp".to_string());
        assert_eq!(input_filename(&m), "GMD_MSP_GC.msp");
        assert!(is_gc_spectrum(input_filename(&m), ""));
        // Sans clé interne (spectre construit à la main, tests) : FILENAME
        m.remove(INPUT_FILENAME_KEY);
        assert_eq!(input_filename(&m), "acquisition.mzML");
    }

    #[test]
    fn di_reconnu_par_le_type_d_instrument() {
        assert!(is_di_spectrum("x.msp", "DI-ESI-QTOF"));
        assert!(is_di_spectrum("x.msp", "DI-PTR-TOF"));
        assert!(is_di_spectrum("x.msp", "di-esi-qTof"));
        assert!(!is_di_spectrum("x.msp", "LC-ESI-QTOF"));
        assert!(!is_di_spectrum("x.msp", "ESI-DIA")); // DIA (acquisition) n'est pas DI
        assert!(!is_di_spectrum("lib_GC.msp", "DI-EI-B")); // GC d'abord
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
    fn gc_reconnu_par_le_type_d_instrument_ou_le_nom_de_fichier() {
        for it in ["GC-EI-TOF", "GC-APCI-QTOF", "EI-B", "EI-EBEB", "EI-QTOF", "GC-HRMS", "gc-ei-q", "GC"] {
            assert!(is_gc_spectrum("a.msp", it), "{it}");
        }
        assert!(is_gc_spectrum("GMD_20111121_MDN35_ALK_MSP_GC.msp", "")); // suffixe _GC du README
        for it in ["LC-ESI-QTOF", "Q-TOF", "Orbitrap", "ESI-ITFT", "HEIDELBERG", "GCMS", "LC-ESI-QQ", ""] {
            assert!(!is_gc_spectrum("a.msp", it), "{it}");
        }
    }
}
