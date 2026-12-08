// src/database_renormalization.rs
//! Re-normalization of the internal database (datas/internal_databases.parquet) with EXACTLY the RDKit
//! processing applied to the spectra (rdkit_native::process_single): reading, neutralization, standard InChI and
//! InChIKey of the neutralized molecule, normalized SMILES (canonical tautomer if it keeps the same InChI).
//!
//! Goal: the InChIKey of a spectrum and the one of the database are computed the same way, so that the
//! same molecule is found (PubChem step, ontologies), and SMILES are written the same way.
//!
//! Rules:
//! - rewritten columns: INCHI, INCHIKEY, SMILES, FORMULA, EXACTMASS, AVERAGEMASS (those that exist);
//!   NAME and ontologies are copied as-is;
//! - the starting molecule is chosen as in the pipeline: the INCHI if it exists, otherwise the SMILES;
//! - no desalting (no precursor m/z in the database): like a spectrum without m/z;
//! - a molecule RDKit cannot read keeps its original values;
//! - two rows can end up with the same InChIKey: they are counted; when reading, FragHub keeps the
//!   last one (same rule as for the duplicates already present);
//! - RDKit cache: the RDKIT_VERSION column gets the RDKit version (e.g. "2026.09.1") on each row whose
//!   starting molecule is an InChI and whose computation gave everything (InChI, InChIKey, SMILES, formula, masses)
//!   with that same InChI; empty otherwise. A spectrum that has exactly this InChI then gets the values of the
//!   row instead of being recomputed (rdkit_native::DbCache): it is the same computation on the same input;
//! - a file without a structure column is copied byte for byte;
//! - files are written into a NEW folder: the original database is never modified;
//! - each file is first written under a temporary name then renamed: a file present in the
//!   output folder is complete;
//! - each computed molecule is appended to a checkpoint file (<file>.reprise): after a stop
//!   (Ctrl+C, crash), the next run resumes at the exact molecule;
//! - molecules that take more than one minute are recorded in _molecules_lentes.tsv (duration in s,
//!   file, row, molecule);
//! - diagnostic mode (environment variable FRAGHUB_RENORM_MAX_SECS=N): the tautomer search of a
//!   molecule is stopped after N seconds; the molecule is recorded in _molecules_trop_longues.tsv (same
//!   format), NOT in the checkpoint file, and its .parquet file is therefore not written. A following run
//!   with the time limit skips the molecules already recorded; without the time limit, it computes them
//!   normally. The time limit never changes a written result: a molecule is computed entirely or
//!   not at all. RDKit only checks the time between two tautomer transformations: on very large
//!   aromatic systems, it stays for hours in a step that cannot be interrupted. The main thread
//!   therefore also watches the molecules in progress: beyond the time limit, it records them itself
//!   (only once) and their result, if it ever arrives, is ignored. When only recorded molecules
//!   remain in progress, the program ends without waiting for them;
//! - drop (FRAGHUB_RENORM_DROP_TOO_LONG=1, with the time limit): the molecules recorded as too long are
//!   REMOVED from the output database (row deleted) and their file is written. Only use after having
//!   checked that none of them is a natural product (COCONUT, LOTUS): those are computed without a time limit;
//! - keep (FRAGHUB_RENORM_KEEP_TOO_LONG=1, with the time limit): the molecules recorded as too long KEEP
//!   their original values, without the RDKIT_VERSION mark (like an unreadable molecule), and their file is
//!   written. The RDKit cache therefore never reuses them: a spectrum of that molecule is always computed.
//!   Incompatible with drop.
use polars::prelude::*;
use pyo3::prelude::*;
use rayon::prelude::*;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::globals_vars::INDIGO_SMILES_CORRECTION_PATTERN;

/// Counters of a re-normalization.
#[derive(Default, Debug, Clone, Copy, PartialEq)]
pub struct RenormStats {
    pub rows: usize,
    /// Rows with a structure (INCHI or SMILES)
    pub with_structure: usize,
    /// InChIKey different after normalization
    pub key_changed: usize,
    /// SMILES different after normalization
    pub smiles_changed: usize,
    /// Molecule RDKit cannot read: original values kept
    pub failed: usize,
    /// InChIKeys present on several rows after normalization (computed over the whole database)
    pub duplicate_keys: usize,
    /// Rows marked for the RDKit cache (RDKIT_VERSION column)
    pub rdkit_marked: usize,
}

impl RenormStats {
    fn add(&mut self, o: &RenormStats) {
        self.rows += o.rows; self.with_structure += o.with_structure; self.key_changed += o.key_changed;
        self.smiles_changed += o.smiles_changed; self.failed += o.failed; self.rdkit_marked += o.rdkit_marked;
    }
}

/// Text column of a table, or None if it is missing or is not text (e.g. entirely empty column).
fn text_column<'a>(df: &'a DataFrame, name: &str) -> Option<&'a StringChunked> {
    df.column(name).ok().and_then(|s| s.str().ok())
}

fn usable(v: Option<&str>) -> Option<&str> {
    v.filter(|s| !s.is_empty() && *s != "nan")
}

const TEXT_COLS: [&str; 4] = ["INCHI", "INCHIKEY", "SMILES", "FORMULA"];
const MASS_COLS: [&str; 2] = ["EXACTMASS", "AVERAGEMASS"];

/// RDKit result of a row: None = no structure; Some(empty) = unreadable molecule (row kept as
/// is); Some(values) = recomputed values.
type RowResult = Option<Vec<(&'static str, String)>>;

/// Starting molecule of each row: same choice as rdkit_bridge.rs (InChI first, otherwise SMILES without the
/// "| ..." part). None (for the whole table) if there is neither an INCHI nor a SMILES column.
fn targets_of(df: &DataFrame) -> Option<Vec<Option<String>>> {
    let smiles = text_column(df, "SMILES");
    let inchis = text_column(df, "INCHI");
    if smiles.is_none() && inchis.is_none() { return None; }
    Some((0..df.height()).map(|i| {
        let inchi = inchis.and_then(|c| c.get(i));
        let smi = smiles.and_then(|c| c.get(i));
        match (usable(inchi), usable(smi)) {
            (Some(x), _) => Some(x.to_string()),
            (None, Some(s)) => Some(if s.contains("InChI=") { s.to_string() } else { INDIGO_SMILES_CORRECTION_PATTERN.replace_all(s, "").to_string() }),
            (None, None) => None,
        }
    }).collect())
}

/// RDKit computation of one molecule (without InChIKey, the molecule was not read correctly: empty result).
fn compute_one(target: &str) -> Vec<(&'static str, String)> {
    let out = crate::rdkit_native::process_single(target, "", "");
    if out.iter().any(|(k, _)| *k == "INCHIKEY") { out } else { Vec::new() }
}

/// Like `compute_one`, with a time limit on the tautomer search: None if exceeded.
fn compute_one_limited(target: &str, max_secs: f64) -> Option<Vec<(&'static str, String)>> {
    let out = crate::rdkit_native::process_single_limited(target, "", "", max_secs)?;
    Some(if out.iter().any(|(k, _)| *k == "INCHIKEY") { out } else { Vec::new() })
}

/// Settings of a re-normalization (default: normal computation, without time limit).
#[derive(Default, Debug, Clone, Copy, PartialEq)]
pub struct RenormOptions {
    /// Diagnostic mode: time limit (s) of the tautomer search; None = no limit (normal case)
    pub max_secs: Option<f64>,
    /// With the time limit: the molecules recorded as too long are removed from the output instead of
    /// blocking the writing of their file
    pub drop_too_long: bool,
    /// With the time limit: the molecules recorded as too long keep their original values (without the
    /// RDKIT_VERSION mark) instead of blocking the writing of their file
    pub keep_too_long: bool,
}

impl RenormOptions {
    /// Settings read from the environment: FRAGHUB_RENORM_MAX_SECS=N, FRAGHUB_RENORM_DROP_TOO_LONG=1 and
    /// FRAGHUB_RENORM_KEEP_TOO_LONG=1.
    pub fn from_env() -> Self {
        let max_secs = std::env::var("FRAGHUB_RENORM_MAX_SECS").ok().and_then(|v| v.trim().parse::<f64>().ok()).filter(|&s| s > 0.0);
        let flag = |name: &str| std::env::var(name).map(|v| matches!(v.trim(), "1" | "true" | "oui")).unwrap_or(false);
        RenormOptions {
            max_secs,
            drop_too_long: flag("FRAGHUB_RENORM_DROP_TOO_LONG") && max_secs.is_some(),
            keep_too_long: flag("FRAGHUB_RENORM_KEEP_TOO_LONG") && max_secs.is_some(),
        }
    }

    /// A molecule recorded as too long no longer holds back the writing of its file (drop or keep)
    fn releases_too_long(&self) -> bool { self.drop_too_long || self.keep_too_long }

    /// Fate of the molecules recorded as too long, for the messages
    fn too_long_fate(&self) -> &'static str {
        if self.drop_too_long { "removed from the output" }
        else if self.keep_too_long { "kept with their original values, without the RDKIT_VERSION mark" }
        else { "not written" }
    }
}

/// Molecules already recorded as too long: (file, row).
fn read_too_long(path: &Path) -> std::collections::HashSet<(String, usize)> {
    fs::read_to_string(path).unwrap_or_default().lines().filter_map(|l| {
        let mut f = l.split('\t');
        let _secs = f.next()?;
        let name = f.next()?.to_string();
        let row = f.next()?.parse().ok()?;
        Some((name, row))
    }).collect()
}

/// Row usable by the RDKit cache: starting molecule = InChI, and full computation that gives back this InChI.
fn cache_ready(target: Option<&str>, result: &RowResult) -> bool {
    let (Some(t), Some(v)) = (target, result) else { return false };
    t.starts_with("InChI=")
        && OUTPUT_KEYS.iter().all(|k| v.iter().any(|x| x.0 == *k && !x.1.is_empty()))
        && v.iter().any(|x| x.0 == "INCHI" && x.1 == t)
}

/// Applies the results to the table: rewritten columns, RDKIT_VERSION mark (`version`) and counters.
fn apply_results(df: &DataFrame, results: &[RowResult], targets: &[Option<String>], version: &str) -> PolarsResult<(DataFrame, RenormStats)> {
    let n = df.height();
    let keys = text_column(df, "INCHIKEY");
    let smiles = text_column(df, "SMILES");
    let mut stats = RenormStats { rows: n, ..Default::default() };
    for (i, r) in results.iter().enumerate() {
        match r {
            None => {}
            Some(v) if v.is_empty() => { stats.with_structure += 1; stats.failed += 1; }
            Some(v) => {
                stats.with_structure += 1;
                let g = |k: &str| v.iter().find(|x| x.0 == k).map(|x| x.1.as_str());
                if g("INCHIKEY") != keys.and_then(|c| c.get(i)) { stats.key_changed += 1; }
                if g("SMILES") != smiles.and_then(|c| c.get(i)) { stats.smiles_changed += 1; }
            }
        }
    }
    let new_value = |i: usize, col: &str| -> Option<&str> {
        results[i].as_ref().and_then(|v| v.iter().find(|x| x.0 == col).map(|x| x.1.as_str()))
    };
    let mut out = df.clone();
    for col in TEXT_COLS {
        let Some(old) = text_column(df, col) else { continue };
        let values: Vec<Option<String>> = (0..n).map(|i| match &results[i] {
            Some(v) if !v.is_empty() => new_value(i, col).map(|s| s.to_string()).or_else(|| old.get(i).map(|s| s.to_string())),
            _ => old.get(i).map(|s| s.to_string()),
        }).collect();
        out.replace(col, Series::new(col, values))?;
    }
    for col in MASS_COLS {
        let Ok(old) = df.column(col).and_then(|s| s.f64().map(|c| c.clone())) else { continue };
        let values: Vec<Option<f64>> = (0..n).map(|i| match &results[i] {
            Some(v) if !v.is_empty() => new_value(i, col).and_then(|s| s.parse::<f64>().ok()).or(old.get(i)),
            _ => old.get(i),
        }).collect();
        out.replace(col, Series::new(col, values))?;
    }
    let marks: Vec<Option<&str>> = (0..n).map(|i| {
        cache_ready(targets.get(i).and_then(|t| t.as_deref()), &results[i]).then_some(version)
    }).collect();
    stats.rdkit_marked = marks.iter().filter(|m| m.is_some()).count();
    let marks = Series::new(crate::rdkit_native::RDKIT_VERSION_COLUMN, marks);
    if out.column(crate::rdkit_native::RDKIT_VERSION_COLUMN).is_ok() {
        out.replace(crate::rdkit_native::RDKIT_VERSION_COLUMN, marks)?;
    } else {
        out.with_column(marks)?;
    }
    Ok((out, stats))
}

/// Re-normalizes a table in one go (used by the tests). None if the table has no structure.
pub fn renormalize_frame(df: &DataFrame) -> PolarsResult<Option<(DataFrame, RenormStats)>> {
    let Some(targets) = targets_of(df) else { return Ok(None) };
    let results: Vec<RowResult> = targets.par_iter().map(|t| t.as_deref().map(compute_one)).collect();
    apply_results(df, &results, &targets, &crate::rdkit_native::rdkit_version()).map(Some)
}

// ------------------------------------------------------------------------------------------------
// Checkpoint file: each computed molecule is appended to it (one JSON line); a stop (Ctrl+C,
// crash, restart) therefore loses nothing: at the next run, the molecules already present are not
// recomputed. The file is deleted when the corresponding .parquet file is written.
// ------------------------------------------------------------------------------------------------

const OUTPUT_KEYS: [&str; 6] = ["INCHI", "INCHIKEY", "SMILES", "FORMULA", "EXACTMASS", "AVERAGEMASS"];

fn static_key(k: &str) -> Option<&'static str> {
    OUTPUT_KEYS.iter().copied().find(|x| *x == k)
}

fn checkpoint_line(row: usize, out: &[(&'static str, String)]) -> String {
    let pairs: Vec<serde_json::Value> = out.iter().map(|(k, v)| serde_json::json!([k, v])).collect();
    format!("{}\n", serde_json::json!({"i": row, "r": pairs}))
}

/// Reads a checkpoint file; a truncated last line (abrupt stop) is ignored.
fn read_checkpoint(path: &Path, results: &mut [RowResult]) -> usize {
    let Ok(text) = fs::read_to_string(path) else { return 0 };
    let mut n = 0;
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let Some(i) = v["i"].as_u64().map(|x| x as usize) else { continue };
        let Some(arr) = v["r"].as_array() else { continue };
        if i >= results.len() { continue; }
        let mut out = Vec::new();
        for p in arr {
            if let (Some(k), Some(val)) = (p[0].as_str().and_then(static_key), p[1].as_str()) {
                out.push((k, val.to_string()));
            }
        }
        if results[i].is_none() { n += 1; }
        results[i] = Some(out);
    }
    n
}

/// Progress sent to the display.
pub struct Progress {
    pub done: usize,
    pub total: usize,
    pub files_done: usize,
    pub files_total: usize,
    /// Molecules in progress for more than one minute: (seconds, file, molecule)
    pub slow: Vec<(f64, String, String)>,
}

/// Threshold beyond which a molecule is reported as slow (display and _molecules_lentes.tsv).
const SLOW_SECS: f64 = 60.0;

/// Beyond this number of heavy atoms (all atoms except H), a molecule is kept for the end:
/// the tautomer of very big molecules (porphyrin chains, nanographenes, foldamers of more than
/// 200 atoms...) can take hours, and twelve of them kept all the cores busy while the
/// rest of the database waited. Can be set with the FRAGHUB_RENORM_BIG_ATOMS environment variable.
/// Only changes the ORDER of the computation: the result of each molecule is the same.
const BIG_ATOMS_DEFAULT: usize = 100;

fn big_atoms_threshold() -> usize {
    std::env::var("FRAGHUB_RENORM_BIG_ATOMS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(BIG_ATOMS_DEFAULT)
}

/// Number of heavy atoms of a molecule, read from the InChI formula ("InChI=1S/C216H184N16O8/..." -> 240;
/// "C10H12.2ClH" -> 10 + 2). For a SMILES: number of atom symbols other than H (estimate good enough
/// for sorting).
fn heavy_atoms(target: &str) -> usize {
    if let Some(rest) = target.strip_prefix("InChI=") {
        let formula = rest.split('/').nth(1).unwrap_or("");
        return formula.split('.').map(|comp| {
            let digits: String = comp.chars().take_while(|c| c.is_ascii_digit()).collect();
            let mult: usize = digits.parse().unwrap_or(1);
            let body = &comp[digits.len()..];
            let mut n = 0usize;
            let chars: Vec<char> = body.chars().collect();
            let mut i = 0;
            while i < chars.len() {
                if chars[i].is_ascii_uppercase() {
                    let mut sym = chars[i].to_string();
                    i += 1;
                    while i < chars.len() && chars[i].is_ascii_lowercase() { sym.push(chars[i]); i += 1; }
                    let mut num = String::new();
                    while i < chars.len() && chars[i].is_ascii_digit() { num.push(chars[i]); i += 1; }
                    if sym != "H" { n += num.parse::<usize>().unwrap_or(1); }
                } else {
                    i += 1;
                }
            }
            n * mult
        }).sum();
    }
    // SMILES: uppercase letters (C, N, O, Cl, Br...) and aromatic atoms (c, n, o, s, p, b), except H
    let b = target.as_bytes();
    let mut n = 0;
    for (i, &c) in b.iter().enumerate() {
        let prev_upper = i > 0 && (b[i - 1] == b'C' || b[i - 1] == b'B'); // "Cl", "Br": a single unit
        match c {
            b'A'..=b'Z' if c != b'H' => n += 1,
            b'c' | b'n' | b'o' | b's' | b'p' | b'b' if !prev_upper => n += 1,
            _ => {}
        }
    }
    n
}

struct Part {
    name: String,
    path: std::path::PathBuf,
    dest: std::path::PathBuf,
    checkpoint: std::path::PathBuf,
    targets: Vec<Option<String>>,
    results: std::sync::Mutex<Vec<RowResult>>,
    remaining: AtomicUsize,
    writer: std::sync::Mutex<Option<std::io::BufWriter<fs::File>>>,
    written: AtomicBool,
    /// Rows recorded as too long (diagnostic mode): never computed; removed from the output in drop mode
    too_long_rows: std::sync::Mutex<std::collections::BTreeSet<usize>>,
}

/// Molecule in progress on a computation thread.
#[derive(Clone, Copy)]
struct Running {
    start: Instant,
    part: usize,
    row: usize,
    /// Already recorded as too long by the main thread: its result will be ignored
    noted: bool,
}

/// Data shared between the main thread and the computation thread.
struct Shared {
    parts: Vec<Part>,
    /// (file, row) in computation order
    queue: Vec<(usize, usize)>,
    next: AtomicUsize,
    done: AtomicUsize,
    cancel: AtomicBool,
    /// Threads that have taken (or are taking) a molecule and have not finished it
    active: AtomicUsize,
    /// Molecule in progress on each thread
    running: std::sync::Mutex<Vec<Option<Running>>>,
    slow_log: std::sync::Mutex<fs::File>,
    /// Diagnostic mode: settings and file of the too-long molecules
    opts: RenormOptions,
    too_long_log: std::sync::Mutex<Option<fs::File>>,
    too_long: AtomicUsize,
}

impl Shared {
    /// Records a too-long molecule (one line in _molecules_trop_longues.tsv): it counts as
    /// processed, without a result or a checkpoint line; in drop mode, it no longer holds back the writing of
    /// its file. Called only once per molecule, by the computation thread (RDKit stopped by the time
    /// limit) or by the main thread (RDKit that does not stop).
    fn note_too_long(&self, secs: f64, p: usize, row: usize) {
        use std::io::Write;
        let part = &self.parts[p];
        if let Some(f) = self.too_long_log.lock().unwrap().as_mut() {
            let _ = writeln!(f, "{secs:.0}\t{}\t{row}\t{}", part.name, part.targets[row].as_deref().unwrap_or(""));
            let _ = f.flush();
        }
        part.too_long_rows.lock().unwrap().insert(row);
        if self.opts.releases_too_long() { part.remaining.fetch_sub(1, Ordering::Relaxed); }
        self.too_long.fetch_add(1, Ordering::Relaxed);
        self.done.fetch_add(1, Ordering::Relaxed);
    }

    /// Main thread: records the molecules in progress for longer than the time limit (RDKit may never
    /// stop them). Returns true if nothing is left to wait for: empty queue and all the molecules
    /// still in progress recorded.
    fn watch_running(&self, now: Instant) -> bool {
        let mut running = self.running.lock().unwrap();
        if let Some(limit) = self.opts.max_secs {
            for r in running.iter_mut().flatten() {
                if !r.noted && now.duration_since(r.start).as_secs_f64() > limit {
                    r.noted = true;
                    self.note_too_long(now.duration_since(r.start).as_secs_f64(), r.part, r.row);
                }
            }
        }
        let noted = running.iter().flatten().filter(|r| r.noted).count();
        self.next.load(Ordering::Relaxed) >= self.queue.len() && self.active.load(Ordering::Relaxed) == noted
    }

    /// Computation thread: end of a molecule. `out`: None if RDKit was stopped by the time limit.
    /// The result of a molecule already recorded by the main thread is ignored.
    fn finish(&self, slot: usize, p: usize, row: usize, out: Option<Vec<(&'static str, String)>>, secs: f64) {
        use std::io::Write;
        let noted = {
            let mut running = self.running.lock().unwrap();
            let noted = running[slot].map_or(false, |r| r.noted);
            running[slot] = None;
            self.active.fetch_sub(1, Ordering::Relaxed);
            noted
        };
        if noted { return; }
        let part = &self.parts[p];
        let Some(out) = out else { self.note_too_long(secs, p, row); return };
        if secs >= SLOW_SECS {
            let _ = writeln!(self.slow_log.lock().unwrap(), "{secs:.0}\t{}\t{row}\t{}", part.name, part.targets[row].as_deref().unwrap_or(""));
        }
        if let Some(w) = part.writer.lock().unwrap().as_mut() {
            let _ = w.write_all(checkpoint_line(row, &out).as_bytes());
        }
        part.results.lock().unwrap()[row] = Some(out);
        part.remaining.fetch_sub(1, Ordering::Relaxed);
        self.done.fetch_add(1, Ordering::Relaxed);
    }
}

/// Re-normalizes all the *.parquet files of `input_dir` into `output_dir` (same file names).
///
/// A single queue for the whole database: files are taken in order, and within each file
/// the longest molecules first; a free thread always takes the next molecule, even if it
/// is in the following file (no more idle cores during the last molecules of a file).
/// A file is written as soon as all its molecules are computed.
///
/// `progress` is called every 0.5 s; if it returns false, the computation stops (what is computed is
/// kept in the checkpoint files). `only`: names of the files to process (None = all).
/// `opts`: time limit and dropping of too-long molecules (see RenormOptions).
pub fn renormalize_database(
    input_dir: &Path,
    output_dir: &Path,
    only: Option<&[String]>,
    opts: RenormOptions,
    log: &dyn Fn(&str),
    progress: &dyn Fn(&Progress) -> bool,
) -> Result<RenormStats, String> {
    use std::io::Write;
    if input_dir == output_dir { return Err("the output folder must be different from the input folder".into()); }
    if opts.drop_too_long && opts.keep_too_long {
        return Err("FRAGHUB_RENORM_DROP_TOO_LONG and FRAGHUB_RENORM_KEEP_TOO_LONG: choose one or the other".into());
    }
    fs::create_dir_all(output_dir).map_err(|e| e.to_string())?;
    let mut paths: Vec<_> = fs::read_dir(input_dir).map_err(|e| e.to_string())?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().map_or(false, |x| x == "parquet"))
        .filter(|p| only.map_or(true, |o| o.iter().any(|n| Some(n.as_str()) == p.file_name().and_then(|f| f.to_str()))))
        .collect();
    paths.sort();
    if paths.is_empty() { return Err(format!("no .parquet file in {}", input_dir.display())); }
    let files_total = paths.len();
    let t0 = Instant::now();
    let mut total = RenormStats::default();

    // --- Preparation: files already done ignored, files without structure copied, checkpoints read back ---
    let mut parts: Vec<Part> = Vec::new();
    let mut files_done = 0;
    for path in &paths {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let dest = output_dir.join(&name);
        if dest.exists() {
            log(&format!("{name}: already processed, skipped"));
            files_done += 1;
            continue;
        }
        let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
        let df = ParquetReader::new(&mut file).finish().map_err(|e| format!("{}: {e}", path.display()))?;
        let Some(targets) = targets_of(&df) else {
            let tmp = output_dir.join(format!("{name}.en_cours"));
            fs::copy(path, &tmp).map_err(|e| e.to_string())?;
            fs::rename(&tmp, &dest).map_err(|e| e.to_string())?;
            log(&format!("{name}: no structure, copied as-is ({} rows)", df.height()));
            total.rows += df.height();
            files_done += 1;
            continue;
        };
        drop(df);
        let checkpoint = output_dir.join(format!("{name}.reprise"));
        let mut results: Vec<RowResult> = vec![None; targets.len()];
        let resumed = read_checkpoint(&checkpoint, &mut results);
        let remaining = (0..targets.len()).filter(|&i| targets[i].is_some() && results[i].is_none()).count();
        if resumed > 0 {
            log(&format!("{name}: resuming, {resumed} molecules already computed, {remaining} to do"));
        }
        let writer = fs::OpenOptions::new().create(true).append(true).open(&checkpoint)
            .map(|f| std::io::BufWriter::with_capacity(1 << 16, f)).map_err(|e| e.to_string())?;
        parts.push(Part {
            name, path: path.clone(), dest, checkpoint, targets,
            results: std::sync::Mutex::new(results),
            remaining: AtomicUsize::new(remaining),
            writer: std::sync::Mutex::new(Some(writer)),
            written: AtomicBool::new(false),
            too_long_rows: Default::default(),
        });
    }

    // --- Queue: first all the ordinary molecules (files in order, the longest first
    //     within each file), then the very big molecules of the whole database, from the smallest to the
    //     biggest (files that have few of them are written earlier) ---
    let big = big_atoms_threshold();
    let limit = opts.max_secs;
    let too_long_path = output_dir.join("_molecules_trop_longues.tsv");
    let already_too_long = if limit.is_some() { read_too_long(&too_long_path) } else { Default::default() };
    if let Some(s) = limit {
        log(&format!("Diagnostic mode: tautomer search stopped after {s:.0} s; too-long molecules recorded in {} ({})",
            too_long_path.display(), opts.too_long_fate()));
    }
    let mut skipped = 0usize;
    let mut queue: Vec<(usize, usize)> = Vec::new();
    let mut big_queue: Vec<(usize, usize, usize)> = Vec::new();
    for (p, part) in parts.iter().enumerate() {
        let res = part.results.lock().unwrap();
        let mut rows: Vec<usize> = Vec::new();
        for i in (0..part.targets.len()).filter(|&i| part.targets[i].is_some() && res[i].is_none()) {
            if already_too_long.contains(&(part.name.clone(), i)) {
                skipped += 1;
                part.too_long_rows.lock().unwrap().insert(i);
                // In drop or keep mode, a molecule already recorded no longer holds back the writing of the file
                if opts.releases_too_long() { part.remaining.fetch_sub(1, Ordering::Relaxed); }
                continue;
            }
            let atoms = heavy_atoms(part.targets[i].as_ref().unwrap());
            if atoms > big { big_queue.push((atoms, p, i)); } else { rows.push(i); }
        }
        rows.sort_by(|&a, &b| part.targets[b].as_ref().unwrap().len().cmp(&part.targets[a].as_ref().unwrap().len()));
        queue.extend(rows.into_iter().map(|r| (p, r)));
    }
    if skipped > 0 {
        log(&format!("{skipped} molecules already recorded as too long: {}", if opts.releases_too_long() { opts.too_long_fate() }
            else { "skipped (run again without FRAGHUB_RENORM_MAX_SECS to compute them)" }));
    }
    if !big_queue.is_empty() {
        log(&format!("{} very big molecules (more than {big} heavy atoms) kept for the end", big_queue.len()));
    }
    big_queue.sort();
    queue.extend(big_queue.into_iter().map(|(_, p, r)| (p, r)));
    let todo = queue.len();
    let workers = rayon::current_num_threads().max(1);
    // State shared with the computation thread. This thread is not waited for on stop (Ctrl+C): a giant
    // molecule in progress can take hours; what is computed is saved and control is returned right away.
    let shared = std::sync::Arc::new(Shared {
        parts, queue,
        next: AtomicUsize::new(0),
        done: AtomicUsize::new(0),
        cancel: AtomicBool::new(false),
        active: AtomicUsize::new(0),
        running: std::sync::Mutex::new(vec![None; workers + 1]),
        slow_log: std::sync::Mutex::new(
            fs::OpenOptions::new().create(true).append(true).open(output_dir.join("_molecules_lentes.tsv")).map_err(|e| e.to_string())?),
        opts,
        too_long_log: std::sync::Mutex::new(if limit.is_some() {
            Some(fs::OpenOptions::new().create(true).append(true).open(&too_long_path).map_err(|e| e.to_string())?)
        } else { None }),
        too_long: AtomicUsize::new(0),
    });
    let parts = &shared.parts;
    let rdkit_version = crate::rdkit_native::rdkit_version();

    // Writes a finished file (on the main thread)
    let write_part = |part: &Part, total: &mut RenormStats| -> Result<(), String> {
        if let Some(mut w) = part.writer.lock().unwrap().take() { let _ = w.flush(); }
        let t = Instant::now();
        let mut file = fs::File::open(&part.path).map_err(|e| e.to_string())?;
        let df = ParquetReader::new(&mut file).finish().map_err(|e| e.to_string())?;
        let results = std::mem::take(&mut *part.results.lock().unwrap());
        let (mut out, mut st) = apply_results(&df, &results, &part.targets, &rdkit_version).map_err(|e| e.to_string())?;
        // Drop mode: the rows recorded as too long are removed from the output. Keep mode: they have
        // no result, so apply_results leaves them their original values, without the RDKIT_VERSION mark.
        let too_long_rows = part.too_long_rows.lock().unwrap().clone();
        let dropped = if opts.drop_too_long { too_long_rows.clone() } else { Default::default() };
        let kept = if opts.keep_too_long { too_long_rows.len() } else { 0 };
        if !dropped.is_empty() {
            let keep: BooleanChunked = (0..out.height()).map(|i| !dropped.contains(&i)).collect();
            out = out.filter(&keep).map_err(|e| e.to_string())?;
            st.rows -= dropped.len();   // with_structure only counts computed rows: nothing to remove
        }
        let tmp = output_dir.join(format!("{}.en_cours", part.name));
        let f = fs::File::create(&tmp).map_err(|e| e.to_string())?;
        ParquetWriter::new(f).with_compression(ParquetCompression::Zstd(None)).finish(&mut out).map_err(|e| e.to_string())?;
        fs::rename(&tmp, &part.dest).map_err(|e| e.to_string())?;
        let _ = fs::remove_file(&part.checkpoint);
        part.written.store(true, Ordering::Relaxed);
        log(&format!("{}: written - {} rows, {} with structure, {} InChIKey changed, {} SMILES changed, {} unreadable (kept), {} ready for the RDKit cache{} ({:.0} s of writing)",
            part.name, st.rows, st.with_structure, st.key_changed, st.smiles_changed, st.failed, st.rdkit_marked,
            if !dropped.is_empty() { format!(", {} too long removed", dropped.len()) }
            else if kept > 0 { format!(", {kept} too long kept as-is") } else { String::new() },
            t.elapsed().as_secs_f64()));
        total.add(&st);
        Ok(())
    };

    let mut stopped = false;
    let mut error: Option<String> = None;
    let worker = {
        let sh = shared.clone();
        std::thread::spawn(move || {
            (0..workers).into_par_iter().for_each(|_| {
                let slot = rayon::current_thread_index().unwrap_or(workers);
                while !sh.cancel.load(Ordering::Relaxed) {
                    // "active" before taking the molecule: the main thread cannot believe the queue
                    // finished while a thread is taking its last molecule
                    sh.active.fetch_add(1, Ordering::Relaxed);
                    let k = sh.next.fetch_add(1, Ordering::Relaxed);
                    let Some(&(p, row)) = sh.queue.get(k) else { sh.active.fetch_sub(1, Ordering::Relaxed); break };
                    let target = sh.parts[p].targets[row].as_ref().unwrap();
                    let start = Instant::now();
                    sh.running.lock().unwrap()[slot] = Some(Running { start, part: p, row, noted: false });
                    let out = match sh.opts.max_secs {
                        None => Some(compute_one(target)),
                        Some(s) => compute_one_limited(target, s),
                    };
                    sh.finish(slot, p, row, out, start.elapsed().as_secs_f64());
                }
            });
        })
    };
    // Main thread: writes the finished files, shows the progress, records the molecules that exceed the
    // time limit, handles the stop
    let mut abandoned = false;
    loop {
        let finished = worker.is_finished();
        let nothing_left = shared.watch_running(Instant::now());
        for part in parts {
            if !part.written.load(Ordering::Relaxed) && part.remaining.load(Ordering::Relaxed) == 0 && error.is_none() {
                if let Err(e) = write_part(part, &mut total) { error = Some(e); shared.cancel.store(true, Ordering::Relaxed); }
            }
            // The checkpoint file is flushed to disk regularly
            if let Some(w) = part.writer.lock().unwrap().as_mut() { let _ = w.flush(); }
        }
        let slow: Vec<(f64, String, String)> = shared.running.lock().unwrap().iter().flatten()
            .filter(|r| r.start.elapsed().as_secs_f64() >= SLOW_SECS)
            .map(|r| (r.start.elapsed().as_secs_f64(), parts[r.part].name.clone(), parts[r.part].targets[r.row].clone().unwrap_or_default()))
            .collect();
        let written = files_done + parts.iter().filter(|p| p.written.load(Ordering::Relaxed)).count();
        let info = Progress { done: shared.done.load(Ordering::Relaxed), total: todo, files_done: written, files_total, slow };
        if !progress(&info) {
            // Stop requested: the molecules in progress are not waited for (the computation thread will stop by itself
            // after them, or with the end of the program); everything computed is in the checkpoint files.
            stopped = true;
            shared.cancel.store(true, Ordering::Relaxed);
            break;
        }
        if finished || error.is_some() { break; }
        if nothing_left {
            // Only molecules recorded as too long remain, which RDKit may never release: these
            // threads are not waited for (they will stop with the program), their result would be ignored
            abandoned = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    if !stopped && !abandoned && error.is_none() {
        if let Err(panic) = worker.join() { std::panic::resume_unwind(panic); }
    }
    if !stopped && error.is_none() {
        // Files finished during the last loop iteration
        for part in parts {
            if !part.written.load(Ordering::Relaxed) && part.remaining.load(Ordering::Relaxed) == 0 {
                if let Err(e) = write_part(part, &mut total) { error = Some(e); break; }
            }
        }
    }
    for part in parts {
        // Stop: the checkpoint file is flushed without being closed (the computation thread may still write to it)
        if let Some(w) = part.writer.lock().unwrap().as_mut() { let _ = w.flush(); }
    }
    if let Some(e) = error { return Err(e); }
    if stopped { return Err("interrupted".into()); }
    let too_long = shared.too_long.load(Ordering::Relaxed);
    if too_long + skipped > 0 {
        let left = parts.iter().filter(|p| !p.written.load(Ordering::Relaxed)).count();
        let still = shared.running.lock().unwrap().iter().flatten().filter(|r| r.noted).count();
        log(&format!("Diagnostic mode: {too_long} too-long molecules this time ({still} still computing, abandoned), {skipped} already recorded; {} (see {})",
            if opts.drop_too_long { format!("{} rows removed from the output", too_long + skipped) }
            else if opts.keep_too_long { format!("{} rows kept with their original values", too_long + skipped) }
            else { format!("{left} files not written") },
            too_long_path.display()));
    }

    // Duplicate InChIKeys after normalization (over the whole database)
    let mut seen = std::collections::HashMap::<String, usize>::new();
    for path in &paths {
        let dest = output_dir.join(path.file_name().unwrap());
        if let Ok(mut f) = fs::File::open(&dest) {
            if let Ok(df) = ParquetReader::new(&mut f).finish() {
                if let Some(k) = text_column(&df, "INCHIKEY") {
                    for key in k.into_iter().flatten() { *seen.entry(key.to_string()).or_insert(0) += 1; }
                }
            }
        }
    }
    total.duplicate_keys = seen.values().filter(|&&c| c > 1).count();
    log(&format!("TOTAL: {} rows, {} with structure, {} InChIKey changed, {} SMILES changed, {} unreadable (kept), {} InChIKey present several times, {} rows ready for the RDKit cache {} - {:.0} min",
        total.rows, total.with_structure, total.key_changed, total.smiles_changed, total.failed, total.duplicate_keys, total.rdkit_marked, rdkit_version, t0.elapsed().as_secs_f64() / 60.0));
    Ok(total)
}

/// Call from Python: `fraghub_rust.renormalize_internal_database(input_dir, output_dir)`.
/// `only`: list of file names to process (default: all).
/// `prefix`: text added in front of each line; if it is not empty (several processes in the same
/// console), the progress is written on a new line every minute instead of a line
/// that updates itself.
#[pyfunction]
#[pyo3(signature = (input_dir, output_dir, only=None, prefix=String::new()))]
pub fn renormalize_internal_database(py: Python, input_dir: &str, output_dir: &str, only: Option<Vec<String>>, prefix: String) -> PyResult<(usize, usize, usize, usize, usize, usize, usize)> {
    use std::io::Write;
    let t0 = Instant::now();
    let interrupted: std::sync::Mutex<Option<PyErr>> = std::sync::Mutex::new(None);
    let last_line = std::sync::Mutex::new(Instant::now());
    let last_slow = std::sync::Mutex::new(Instant::now());
    let one_line = prefix.is_empty();
    let r = py.allow_threads(|| renormalize_database(
        Path::new(input_dir),
        Path::new(output_dir),
        only.as_deref(),
        RenormOptions::from_env(),
        &|m| println!("\r{prefix}{m}{}", " ".repeat(30)),
        // Progress, slow molecules, and Ctrl+C checked every 0.5 s (Python takes control back for a moment)
        &|p: &Progress| {
            let minutes = t0.elapsed().as_secs_f64() / 60.0;
            let rate = if minutes > 0.0 { p.done as f64 / minutes } else { 0.0 };
            let left = if rate > 0.0 { (p.total - p.done) as f64 / rate } else { f64::NAN };
            let mut text = format!("{prefix}{}/{} files written, {}/{} molecules, {rate:.0} molecules/min, ~{left:.0} min left ({minutes:.0} min elapsed)",
                p.files_done, p.files_total, p.done, p.total);
            if !p.slow.is_empty() {
                let longest = p.slow.iter().map(|s| s.0).fold(0.0, f64::max);
                text.push_str(&format!(", {} long molecule(s) in progress (the longest for {:.0} min)", p.slow.len(), longest / 60.0));
            }
            if one_line {
                print!("\r{text}   ");
            } else {
                let mut last = last_line.lock().unwrap();
                if last.elapsed() >= Duration::from_secs(60) { println!("{text}"); *last = Instant::now(); }
            }
            // Every 10 minutes: details of the long molecules in progress
            let mut ls = last_slow.lock().unwrap();
            if !p.slow.is_empty() && ls.elapsed() >= Duration::from_secs(600) {
                println!();
                for (secs, file, mol) in &p.slow {
                    let short: String = mol.chars().take(100).collect();
                    println!("{prefix}  in progress for {:.0} min ({file}): {short}{}", secs / 60.0, if mol.chars().count() > 100 { "..." } else { "" });
                }
                *ls = Instant::now();
            }
            let _ = std::io::stdout().flush();
            match Python::with_gil(|py| py.check_signals()) {
                Ok(()) => true,
                Err(e) => { *interrupted.lock().unwrap() = Some(e); false }
            }
        },
    ));
    if let Some(e) = interrupted.into_inner().unwrap() {
        println!("\nStopped. What is computed is kept (.reprise files): running the script again resumes where it stopped.");
        return Err(e);
    }
    match r {
        Ok(s) => Ok((s.rows, s.with_structure, s.key_changed, s.smiles_changed, s.failed, s.duplicate_keys, s.rdkit_marked)),
        Err(e) => Err(pyo3::exceptions::PyRuntimeError::new_err(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compound_db::CompoundDb;

    fn frame() -> DataFrame {
        let classes = Series::new("NPCLASS_PATHWAY", &[Some("Alkaloids"), None, Some("Terpenoids"), Some("X")])
            .cast(&DataType::Categorical(None, Default::default())).unwrap();
        DataFrame::new(vec![
            // 1: iminol form -> amide SMILES, same key; 2: ethanol unchanged;
            // 3: charged carboxylate -> neutralized, key and formula change; 4: unreadable; 5: without structure
            Series::new("INCHIKEY", &[Some("OKJIRPAQVSHGFK-UHFFFAOYSA-N"), Some("LFQSCWFLJHTTHZ-UHFFFAOYSA-N"), Some("QTBSBXVTEAMEQO-UHFFFAOYSA-M"), Some("XXXXXXXXXXXXXX-UHFFFAOYSA-N"), None]),
            Series::new("INCHI", &[None::<&str>, Some("InChI=1S/C2H6O/c1-2-3/h3H,2H2,1H3"), None, None, None]),
            Series::new("SMILES", &[Some("CC(O)=NCC(=O)O"), Some("CCO"), Some("CC(=O)[O-]"), Some("pas un smiles"), None]),
            Series::new("FORMULA", &[Some("C4H7NO3"), Some("C2H6O"), Some("C2H3O2-"), Some("?"), None]),
            Series::new("NAME", &[Some("acetylglycine"), Some("ethanol"), Some("acetate"), Some("illisible"), Some("vide")]),
            Series::new("EXACTMASS", &[Some(117.0), Some(46.0), Some(59.0), Some(f64::NAN), Some(1.0)]),
            classes.extend_constant(AnyValue::Null, 1).unwrap(),
        ]).unwrap()
    }

    #[test]
    fn structure_columns_recomputed_rest_copied() {
        let df = frame();
        let (out, st) = renormalize_frame(&df).unwrap().unwrap();
        assert_eq!((st.rows, st.with_structure, st.failed), (5, 4, 1));
        let col = |c: &str| out.column(c).unwrap().str().unwrap().clone();
        let (k, s, f) = (col("INCHIKEY"), col("SMILES"), col("FORMULA"));
        // Same processing as the spectra
        let same = |m: &str, c: &str| crate::rdkit_native::process_single(m, "", "").into_iter().find(|x| x.0 == c).unwrap().1;
        assert_eq!(s.get(0), Some("CC(=O)NCC(=O)O"));
        assert_eq!(k.get(0), Some(same("CC(O)=NCC(=O)O", "INCHIKEY").as_str()));
        assert_eq!(s.get(1), Some("CCO"));
        assert_eq!(k.get(2), Some(same("CC(=O)[O-]", "INCHIKEY").as_str())); // neutralized acetic acid
        assert_eq!(f.get(2), Some("C2H4O2"));
        // unreadable and without structure: unchanged
        assert_eq!((k.get(3), s.get(3), f.get(3)), (Some("XXXXXXXXXXXXXX-UHFFFAOYSA-N"), Some("pas un smiles"), Some("?")));
        assert_eq!((k.get(4), s.get(4)), (None, None));
        let m = out.column("EXACTMASS").unwrap().f64().unwrap().clone();
        assert!((m.get(2).unwrap() - 60.021129).abs() < 1e-5);
        assert_eq!(m.get(4), Some(1.0));
        for c in ["NAME", "NPCLASS_PATHWAY"] {
            assert!(out.column(c).unwrap().equals_missing(df.column(c).unwrap()), "column {c} modified");
        }
    }

    #[test]
    fn database_read_back_by_fraghub() {
        let dir = std::env::temp_dir().join(format!("fraghub_renorm_{}", std::process::id()));
        let (src, dst) = (dir.join("in"), dir.join("out"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&src).unwrap();
        let mut df = frame();
        ParquetWriter::new(fs::File::create(src.join("part_0000.parquet")).unwrap()).finish(&mut df).unwrap();
        let mut without = DataFrame::new(vec![Series::new("INCHIKEY", &[Some("ZZZZZZZZZZZZZZ-UHFFFAOYSA-N")]), Series::new("EXACTMASS", &[Some(3.0)])]).unwrap();
        ParquetWriter::new(fs::File::create(src.join("part_0001.parquet")).unwrap()).finish(&mut without).unwrap();
        let st = renormalize_database(&src, &dst, None, RenormOptions::default(), &|_| {}, &|_: &Progress| true).unwrap();
        assert_eq!(st.duplicate_keys, 0);
        assert_eq!(fs::read(src.join("part_0001.parquet")).unwrap(), fs::read(dst.join("part_0001.parquet")).unwrap());
        let db = CompoundDb::load(&dst, "INCHIKEY");
        let key = crate::rdkit_native::process_single("CC(=O)[O-]", "", "").into_iter().find(|x| x.0 == "INCHIKEY").unwrap().1;
        let loc = db.locate(&key).expect("neutralized key found");
        assert_eq!(db.value(loc, db.column_id("NAME").unwrap()).as_deref(), Some("acetate"));
        assert!(db.locate("ZZZZZZZZZZZZZZ-UHFFFAOYSA-N").is_some());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resume_at_the_exact_molecule() {
        let dir = std::env::temp_dir().join(format!("fraghub_renorm_stop_{}", std::process::id()));
        let (src, dst, ref_) = (dir.join("in"), dir.join("out"), dir.join("ref"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&src).unwrap();
        for name in ["part_0000.parquet", "part_0001.parquet"] {
            let mut df = frame();
            ParquetWriter::new(fs::File::create(src.join(name)).unwrap()).finish(&mut df).unwrap();
        }
        // Reference: processing in one go
        renormalize_database(&src, &ref_, None, RenormOptions::default(), &|_| {}, &|_: &Progress| true).unwrap();

        // Stop requested from the start: "interrupted" error, no half-written .en_cours file left
        let r = renormalize_database(&src, &dst, None, RenormOptions::default(), &|_| {}, &|_: &Progress| false);
        assert!(r.is_err());
        assert!(fs::read_dir(&dst).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".en_cours")));
        // Hand-made checkpoint file: row 0 of the 2nd file is "already computed" with a marker SMILES;
        // it must be reused as-is (proof that the checkpoint avoids recomputation)
        let _ = fs::remove_file(dst.join("part_0001.parquet"));
        fs::write(dst.join("part_0001.parquet.reprise"),
            format!("{}{{coupé", checkpoint_line(0, &[("INCHIKEY", "OKJIRPAQVSHGFK-UHFFFAOYSA-N".into()), ("SMILES", "REPERE".into())]))).unwrap();
        let st = renormalize_database(&src, &dst, None, RenormOptions::default(), &|_| {}, &|_: &Progress| true).unwrap();
        assert!(st.rows <= 10);
        assert!(!dst.join("part_0001.parquet.reprise").exists(), "checkpoint file deleted after writing");
        let read = |p: &Path| { let mut f = fs::File::open(p).unwrap(); ParquetReader::new(&mut f).finish().unwrap() };
        let smi = read(&dst.join("part_0001.parquet")).column("SMILES").unwrap().str().unwrap().get(0).map(|s| s.to_string());
        assert_eq!(smi.as_deref(), Some("REPERE"));
        // The 1st file, for its part, is identical to the reference
        assert!(read(&dst.join("part_0000.parquet")).equals_missing(&read(&ref_.join("part_0000.parquet"))));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn diagnostic_mode_time_limit() {
        // Macrocycle C99H90O54 (about 270 s of tautomer without limit): stopped quickly, no result kept
        let t = Instant::now();
        assert!(compute_one_limited(GIANT, 3.0).is_none());
        assert!(t.elapsed() < Duration::from_secs(60), "stopped in {:?}", t.elapsed());
        // Ordinary molecules: same result as in normal computation, with or without time limit
        for m in ["InChI=1S/C9H8O4/c1-6(10)13-8-5-3-2-4-7(8)9(11)12/h2-5H,1H3,(H,11,12)", "CC(=O)Oc1ccccc1C(=O)O",
                  "O=C1NC(=O)C=C1", "Oc1ccncc1", "C[C@@H](N)C(=O)O"] {
            assert_eq!(compute_one_limited(m, 60.0), Some(compute_one(m)), "{m}");
        }
        // The time limit does not stay active after the call: normal computation afterwards on the same thread
        assert!(!compute_one("Oc1ccncc1").is_empty());
        // List of too-long molecules read back (file, row)
        let dir = std::env::temp_dir().join(format!("fraghub_renorm_tl_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("_molecules_trop_longues.tsv");
        fs::write(&f, "301\tpart_0002.parquet\t17\tInChI=1S/C...\n300\tpart_0005.parquet\t4\tCC\ncoupé").unwrap();
        let set = read_too_long(&f);
        assert_eq!(set.len(), 2);
        assert!(set.contains(&("part_0002.parquet".to_string(), 17)));
        let _ = fs::remove_dir_all(&dir);
    }

    const GIANT: &str = "InChI=1S/C99H90O54/c100-82(101)28-136-64-12-48-2-50-14-70(142-34-88(112)113)52(16-68(50)140-32-86(108)109)4-54-18-74(146-38-92(120)121)56(20-72(54)144-36-90(116)117)6-58-22-78(150-42-96(128)129)60(24-76(58)148-40-94(124)125)8-62-26-81(153-45-99(134)135)63(27-80(62)152-44-98(132)133)9-61-25-77(149-41-95(126)127)59(23-79(61)151-43-97(130)131)7-57-21-73(145-37-91(118)119)55(19-75(57)147-39-93(122)123)5-53-17-69(141-33-87(110)111)51(15-71(53)143-35-89(114)115)3-49-13-65(137-29-83(102)103)47(11-67(49)139-31-85(106)107)1-46(64)10-66(48)138-30-84(104)105/h10-27H,1-9,28-45H2,(H,100,101)(H,102,103)(H,104,105)(H,106,107)(H,108,109)(H,110,111)(H,112,113)(H,114,115)(H,116,117)(H,118,119)(H,120,121)(H,122,123)(H,124,125)(H,126,127)(H,128,129)(H,130,131)(H,132,133)(H,134,135)";

    /// Shared state reduced to one file (the one of `frame()`), to test the watching without RDKit.
    fn shared_for_test(dir: &Path, opts: RenormOptions) -> Shared {
        use std::sync::Mutex;
        let targets = targets_of(&frame()).unwrap();
        let n = targets.iter().filter(|t| t.is_some()).count();
        let checkpoint = dir.join("part_0000.parquet.reprise");
        let writer = std::io::BufWriter::new(fs::OpenOptions::new().create(true).append(true).open(&checkpoint).unwrap());
        let part = Part {
            name: "part_0000.parquet".into(), path: dir.join("in.parquet"), dest: dir.join("part_0000.parquet"), checkpoint,
            results: Mutex::new(vec![None; targets.len()]), remaining: AtomicUsize::new(n), targets,
            writer: Mutex::new(Some(writer)), written: AtomicBool::new(false), too_long_rows: Default::default(),
        };
        Shared {
            parts: vec![part], queue: vec![(0, 0), (0, 1)], next: AtomicUsize::new(2), done: AtomicUsize::new(0),
            cancel: AtomicBool::new(false), active: AtomicUsize::new(0), running: Mutex::new(vec![None; 2]),
            slow_log: Mutex::new(fs::File::create(dir.join("_molecules_lentes.tsv")).unwrap()), opts,
            too_long_log: Mutex::new(Some(fs::File::create(dir.join("_molecules_trop_longues.tsv")).unwrap())),
            too_long: AtomicUsize::new(0),
        }
    }

    #[test]
    fn watching_by_the_main_thread() {
        // A molecule in progress for 400 s with a limit of 300 s: recorded only once by the main
        // thread, its result ignored when it arrives; an ordinary molecule is processed normally.
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("fraghub_renorm_watch_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let sh = shared_for_test(&dir, RenormOptions { max_secs: Some(300.0), ..Default::default() });
        let now = Instant::now();
        let long_ago = now.checked_sub(Duration::from_secs(400)).unwrap();
        let remaining = sh.parts[0].remaining.load(Ordering::Relaxed);
        // Nothing in progress, empty queue: nothing left to wait for
        assert!(sh.watch_running(now));
        // Molecule 1 in progress for 400 s on thread 0
        sh.active.store(1, Ordering::Relaxed);
        sh.running.lock().unwrap()[0] = Some(Running { start: long_ago, part: 0, row: 1, noted: false });
        assert!(sh.watch_running(now), "only a recorded molecule is left: nothing left to wait for");
        assert!(sh.watch_running(now));
        let tsv = || fs::read_to_string(dir.join("_molecules_trop_longues.tsv")).unwrap();
        let lines: Vec<String> = tsv().lines().map(String::from).collect();
        assert_eq!(lines.len(), 1, "recorded only once: {lines:?}");
        assert_eq!(lines[0], format!("400\tpart_0000.parquet\t1\t{}", sh.parts[0].targets[1].as_ref().unwrap()));
        assert_eq!((sh.too_long.load(Ordering::Relaxed), sh.done.load(Ordering::Relaxed)), (1, 1));
        assert_eq!(sh.parts[0].remaining.load(Ordering::Relaxed), remaining, "without drop, the file stays held back");
        // Its result arrives: ignored (no checkpoint, no result, nothing counted)
        sh.finish(0, 0, 1, Some(vec![("SMILES", "TARD".into())]), 400.0);
        sh.parts[0].writer.lock().unwrap().as_mut().unwrap().flush().unwrap();
        assert_eq!(fs::read_to_string(dir.join("part_0000.parquet.reprise")).unwrap(), "");
        assert!(sh.parts[0].results.lock().unwrap()[1].is_none());
        assert_eq!((sh.too_long.load(Ordering::Relaxed), sh.done.load(Ordering::Relaxed), sh.active.load(Ordering::Relaxed)), (1, 1, 0));
        assert_eq!(tsv().lines().count(), 1);
        // An ordinary molecule finished in 1 s: checkpoint, result, counters
        sh.active.store(1, Ordering::Relaxed);
        sh.running.lock().unwrap()[1] = Some(Running { start: now, part: 0, row: 0, noted: false });
        assert!(!sh.watch_running(now), "an ordinary molecule in progress: it must be waited for");
        sh.finish(1, 0, 0, Some(vec![("SMILES", "OK".into())]), 1.0);
        sh.parts[0].writer.lock().unwrap().as_mut().unwrap().flush().unwrap();
        assert_eq!(fs::read_to_string(dir.join("part_0000.parquet.reprise")).unwrap(), checkpoint_line(0, &[("SMILES", "OK".into())]));
        assert_eq!(sh.parts[0].results.lock().unwrap()[0].as_ref().unwrap()[0].1, "OK");
        assert_eq!((sh.done.load(Ordering::Relaxed), sh.parts[0].remaining.load(Ordering::Relaxed)), (2, remaining - 1));
        // RDKit stopped by the time limit (None result), molecule not recorded by the main thread: recorded here
        sh.active.store(1, Ordering::Relaxed);
        sh.running.lock().unwrap()[1] = Some(Running { start: now, part: 0, row: 2, noted: false });
        sh.finish(1, 0, 2, None, 300.0);
        assert_eq!(tsv().lines().count(), 2);
        assert_eq!(sh.too_long.load(Ordering::Relaxed), 2);
        // Drop mode: the recorded molecule no longer holds back the file
        let sh2 = shared_for_test(&dir, RenormOptions { max_secs: Some(300.0), drop_too_long: true, ..Default::default() });
        sh2.active.store(1, Ordering::Relaxed);
        sh2.running.lock().unwrap()[0] = Some(Running { start: long_ago, part: 0, row: 1, noted: false });
        assert!(sh2.watch_running(now));
        assert_eq!(sh2.parts[0].remaining.load(Ordering::Relaxed), remaining - 1);
        assert!(sh2.parts[0].too_long_rows.lock().unwrap().contains(&1));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn dropping_too_long_molecules() {
        // File: ethanol, giant macrocycle, acetate. Diagnostic (3 s) without drop: file not written;
        // then with drop: file written without the giant, identical to the direct computation of the other two rows,
        // ordinary molecules reused without recomputation, giant recorded only once.
        let dir = std::env::temp_dir().join(format!("fraghub_renorm_drop_{}", std::process::id()));
        let (src, dst, src2, ref_) = (dir.join("in"), dir.join("out"), dir.join("in2"), dir.join("ref"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&src2).unwrap();
        let mut df = DataFrame::new(vec![
            Series::new("INCHIKEY", &[Some("LFQSCWFLJHTTHZ-UHFFFAOYSA-N"), Some("AAAAAAAAAAAAAA-UHFFFAOYSA-N"), Some("QTBSBXVTEAMEQO-UHFFFAOYSA-M")]),
            Series::new("INCHI", &[Some("InChI=1S/C2H6O/c1-2-3/h3H,2H2,1H3"), Some(GIANT), None]),
            Series::new("SMILES", &[Some("CCO"), None, Some("CC(=O)[O-]")]),
            Series::new("NAME", &[Some("ethanol"), Some("geant"), Some("acetate")]),
        ]).unwrap();
        ParquetWriter::new(fs::File::create(src.join("part_0000.parquet")).unwrap()).finish(&mut df).unwrap();
        let mut without = df.filter(&BooleanChunked::from_slice("k", &[true, false, true])).unwrap();
        ParquetWriter::new(fs::File::create(src2.join("part_0000.parquet")).unwrap()).finish(&mut without).unwrap();
        renormalize_database(&src2, &ref_, None, RenormOptions::default(), &|_| {}, &|_: &Progress| true).unwrap();

        let diag = RenormOptions { max_secs: Some(3.0), ..Default::default() };
        let st = renormalize_database(&src, &dst, None, diag, &|_| {}, &|_: &Progress| true).unwrap();
        assert_eq!(st.rows, 0, "file not written: nothing counted");
        assert!(!dst.join("part_0000.parquet").exists());
        let tsv = dst.join("_molecules_trop_longues.tsv");
        assert_eq!(read_too_long(&tsv), [("part_0000.parquet".to_string(), 1)].into_iter().collect());
        let checkpoint_text = fs::read_to_string(dst.join("part_0000.parquet.reprise")).unwrap();
        assert_eq!(checkpoint_text.lines().count(), 2);

        // Resume with drop: the two checkpoint lines are reused as-is (marker on one of them)
        let marked = checkpoint_text.replace("\"CCO\"", "\"REPERE\"");
        assert_ne!(marked, checkpoint_text);
        fs::write(dst.join("part_0000.parquet.reprise"), &marked).unwrap();
        let st = renormalize_database(&src, &dst, None, RenormOptions { drop_too_long: true, ..diag }, &|_| {}, &|_: &Progress| true).unwrap();
        assert_eq!((st.rows, st.with_structure), (2, 2));
        assert_eq!(fs::read_to_string(&tsv).unwrap().lines().count(), 1, "not recorded again");
        assert!(!dst.join("part_0000.parquet.reprise").exists());
        let read = |p: &Path| { let mut f = fs::File::open(p).unwrap(); ParquetReader::new(&mut f).finish().unwrap() };
        let out = read(&dst.join("part_0000.parquet"));
        assert_eq!(out.height(), 2);
        let names: Vec<Option<&str>> = out.column("NAME").unwrap().str().unwrap().into_iter().collect();
        assert_eq!(names, vec![Some("ethanol"), Some("acetate")]);
        assert_eq!(out.column("SMILES").unwrap().str().unwrap().get(0), Some("REPERE"));
        // Without the marker, identical to the direct computation of the two kept rows
        let reference = read(&ref_.join("part_0000.parquet"));
        let same_cols = |d: &DataFrame| d.select(["INCHIKEY", "INCHI", "NAME"]).unwrap();
        assert!(same_cols(&out).equals_missing(&same_cols(&reference)));
        assert_eq!(out.column("SMILES").unwrap().str().unwrap().get(1), reference.column("SMILES").unwrap().str().unwrap().get(1));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn keeping_too_long_molecules() {
        // Same file as for the drop. Diagnostic (3 s) then keep: file written with its three rows;
        // the giant keeps exactly its original values, without the RDKIT_VERSION mark; the other two rows
        // are computed normally. Drop and keep together: refused.
        let dir = std::env::temp_dir().join(format!("fraghub_renorm_keep_{}", std::process::id()));
        let (src, dst) = (dir.join("in"), dir.join("out"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&src).unwrap();
        let mut df = DataFrame::new(vec![
            Series::new("INCHIKEY", &[Some("LFQSCWFLJHTTHZ-UHFFFAOYSA-N"), Some("AAAAAAAAAAAAAA-UHFFFAOYSA-N"), Some("QTBSBXVTEAMEQO-UHFFFAOYSA-M")]),
            Series::new("INCHI", &[Some("InChI=1S/C2H6O/c1-2-3/h3H,2H2,1H3"), Some(GIANT), None]),
            Series::new("SMILES", &[Some("CCO"), Some("SMILES_GEANT_ORIGINE"), Some("CC(=O)[O-]")]),
            Series::new("FORMULA", &[Some("C2H6O"), Some("FORMULE_ORIGINE"), Some("C2H3O2")]),
            Series::new("NAME", &[Some("ethanol"), Some("geant"), Some("acetate")]),
        ]).unwrap();
        ParquetWriter::new(fs::File::create(src.join("part_0000.parquet")).unwrap()).finish(&mut df).unwrap();

        let both = RenormOptions { max_secs: Some(3.0), drop_too_long: true, keep_too_long: true };
        assert!(renormalize_database(&src, &dst, None, both, &|_| {}, &|_: &Progress| true).is_err());

        let diag = RenormOptions { max_secs: Some(3.0), ..Default::default() };
        renormalize_database(&src, &dst, None, diag, &|_| {}, &|_: &Progress| true).unwrap();
        assert!(!dst.join("part_0000.parquet").exists(), "without keep or drop: file not written");
        let st = renormalize_database(&src, &dst, None, RenormOptions { keep_too_long: true, ..diag }, &|_| {}, &|_: &Progress| true).unwrap();
        assert_eq!((st.rows, st.with_structure, st.rdkit_marked), (3, 2, 1), "the giant is neither computed nor marked");
        assert_eq!(fs::read_to_string(dst.join("_molecules_trop_longues.tsv")).unwrap().lines().count(), 1, "not recorded again");
        assert!(!dst.join("part_0000.parquet.reprise").exists());

        let read = |p: &Path| { let mut f = fs::File::open(p).unwrap(); ParquetReader::new(&mut f).finish().unwrap() };
        let out = read(&dst.join("part_0000.parquet"));
        assert_eq!(out.height(), 3);
        // The giant: all its original values, without the mark
        let giant_out = out.slice(1, 1).select(["INCHIKEY", "INCHI", "SMILES", "FORMULA", "NAME"]).unwrap();
        let giant_in = df.slice(1, 1).select(["INCHIKEY", "INCHI", "SMILES", "FORMULA", "NAME"]).unwrap();
        assert!(giant_out.equals_missing(&giant_in));
        assert_eq!(out.column(crate::rdkit_native::RDKIT_VERSION_COLUMN).unwrap().str().unwrap().get(1), None);
        // The other two: computed normally (ethanol marked for the cache, acetate computed from its SMILES)
        let direct = |i: usize, col: &str| out.column(col).unwrap().str().unwrap().get(i).map(|s| s.to_string());
        assert_eq!(direct(0, "SMILES").as_deref(), Some("CCO"));
        assert_eq!(direct(0, "INCHIKEY").as_deref(), Some("LFQSCWFLJHTTHZ-UHFFFAOYSA-N"));
        assert!(direct(2, "INCHIKEY").is_some());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stop_without_waiting_for_a_giant_molecule() {
        // Macrocycle C99H90O54 from the database: about 270 s of tautomer computation. The stop must return control
        // right away, without waiting for the end of this computation.
        let dir = std::env::temp_dir().join(format!("fraghub_renorm_geant_{}", std::process::id()));
        let (src, dst) = (dir.join("in"), dir.join("out"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&src).unwrap();
        let mut df = DataFrame::new(vec![
            Series::new("INCHIKEY", &[Some("AAAAAAAAAAAAAA-UHFFFAOYSA-N")]),
            Series::new("INCHI", &[Some("InChI=1S/C99H90O54/c100-82(101)28-136-64-12-48-2-50-14-70(142-34-88(112)113)52(16-68(50)140-32-86(108)109)4-54-18-74(146-38-92(120)121)56(20-72(54)144-36-90(116)117)6-58-22-78(150-42-96(128)129)60(24-76(58)148-40-94(124)125)8-62-26-81(153-45-99(134)135)63(27-80(62)152-44-98(132)133)9-61-25-77(149-41-95(126)127)59(23-79(61)151-43-97(130)131)7-57-21-73(145-37-91(118)119)55(19-75(57)147-39-93(122)123)5-53-17-69(141-33-87(110)111)51(15-71(53)143-35-89(114)115)3-49-13-65(137-29-83(102)103)47(11-67(49)139-31-85(106)107)1-46(64)10-66(48)138-30-84(104)105/h10-27H,1-9,28-45H2,(H,100,101)(H,102,103)(H,104,105)(H,106,107)(H,108,109)(H,110,111)(H,112,113)(H,114,115)(H,116,117)(H,118,119)(H,120,121)(H,122,123)(H,124,125)(H,126,127)(H,128,129)(H,130,131)(H,132,133)(H,134,135)")]),
            Series::new("SMILES", &[None::<&str>]),
        ]).unwrap();
        ParquetWriter::new(fs::File::create(src.join("part_0000.parquet")).unwrap()).finish(&mut df).unwrap();
        let t = Instant::now();
        let calls = AtomicUsize::new(0);
        let r = renormalize_database(&src, &dst, None, RenormOptions::default(), &|_| {}, &|_: &Progress| calls.fetch_add(1, Ordering::Relaxed) < 4);
        assert!(r.is_err());
        assert!(t.elapsed() < Duration::from_secs(20), "stopped in {:?}", t.elapsed());
        assert!(!dst.join("part_0000.parquet").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn order_and_results_identical_to_direct_computation() {
        // The queue shared by several files gives exactly the same result as the direct computation
        let dir = std::env::temp_dir().join(format!("fraghub_renorm_same_{}", std::process::id()));
        let (src, dst) = (dir.join("in"), dir.join("out"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&src).unwrap();
        let mut df = frame();
        ParquetWriter::new(fs::File::create(src.join("part_0000.parquet")).unwrap()).finish(&mut df).unwrap();
        renormalize_database(&src, &dst, None, RenormOptions::default(), &|_| {}, &|_: &Progress| true).unwrap();
        let (direct, _) = renormalize_frame(&frame()).unwrap().unwrap();
        let mut f = fs::File::open(dst.join("part_0000.parquet")).unwrap();
        assert!(ParquetReader::new(&mut f).finish().unwrap().equals_missing(&direct));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn heavy_atoms_and_big_molecules_last() {
        assert_eq!(heavy_atoms("InChI=1S/C216H184N16O8/c1-137"), 240);
        assert_eq!(heavy_atoms("InChI=1S/C10H12.2ClH/c1"), 12);
        assert_eq!(heavy_atoms("InChI=1S/H2O/h1H2"), 1);
        assert_eq!(heavy_atoms("InChI=1S/C5H12O5/c6-1"), 10);
        assert_eq!(heavy_atoms("OCC(O)C(O)C(O)CO"), 10);
        assert_eq!(heavy_atoms("c1ccccc1Cl"), 7);
        assert_eq!(heavy_atoms("[Na+].[Cl-]"), 2);
    }

    #[test]
    fn subset_of_files() {
        let dir = std::env::temp_dir().join(format!("fraghub_renorm_only_{}", std::process::id()));
        let (src, dst) = (dir.join("in"), dir.join("out"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&src).unwrap();
        for name in ["part_0000.parquet", "part_0001.parquet"] {
            let mut df = frame();
            ParquetWriter::new(fs::File::create(src.join(name)).unwrap()).finish(&mut df).unwrap();
        }
        let only = vec!["part_0001.parquet".to_string()];
        renormalize_database(&src, &dst, Some(&only), RenormOptions::default(), &|_| {}, &|_: &Progress| true).unwrap();
        assert!(!dst.join("part_0000.parquet").exists());
        assert!(dst.join("part_0001.parquet").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn refuses_to_write_into_the_input_folder() {
        let d = std::env::temp_dir();
        assert!(renormalize_database(&d, &d, None, RenormOptions::default(), &|_| {}, &|_: &Progress| true).is_err());
    }
}

/// Test on a real database: FRAGHUB_RENORM_IN=... FRAGHUB_RENORM_OUT=... cargo test --release -- --ignored real_database --nocapture
#[cfg(test)]
#[test]
#[ignore]
fn real_database() {
    let (i, o) = (std::env::var("FRAGHUB_RENORM_IN").unwrap(), std::env::var("FRAGHUB_RENORM_OUT").unwrap());
    renormalize_database(Path::new(&i), Path::new(&o), None, RenormOptions::from_env(), &|m| println!("{m}"), &|_: &Progress| true).unwrap();
}

