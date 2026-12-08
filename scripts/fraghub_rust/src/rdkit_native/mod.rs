// src/rdkit_native/mod.rs
//! RDKit computation directly in C++ (prebuilt libraries from conda-forge), without Python.
//!
//! For a Python developer: previously, Rust sent all molecules to a Python script
//! (`rdkit_worker.py`, since removed), which spread them over ~20 Python processes (multiprocessing).
//! Here, Rust calls RDKit in C++ through a small bridge (shim.cc) that reproduces EXACTLY the computations
//! of that old script (outputs checked identical), and spreads the work over threads (rayon):
//! a single process, no copying of molecules between processes.
//!
//! `run_parallel` returns the dictionary:
//! key "molecule|adduct|m/z" -> {INCHI, INCHIKEY, SMILES, FORMULA, EXACTMASS, AVERAGEMASS}
//! (a key is missing if the corresponding computation failed).
//!
//! Two optimizations that change no result:
//! - a molecule without "." (or without a readable m/z) gives the same result whatever the adduct and the m/z
//!   (they are only used to choose a fragment): it is computed only once;
//! - distribution through a SHARED QUEUE: each thread takes the next molecule as soon as it is free.
//!   (Before: rayon's `par_iter`, which splits the list into large blocks; measured on 189,752 molecules and
//!   12 threads, some threads finished their block alone: 311 s instead of the possible 201 s.) The longest
//!   molecules always go first.
//!
//! RDKit cache (internal database): a spectrum molecule given by an InChI that is EXACTLY the one of a database
//! row marked RDKIT_VERSION = RDKit version used here is not recomputed: INCHI, INCHIKEY, SMILES, FORMULA,
//! EXACTMASS and AVERAGEMASS are taken from that row. The result is identical to the computation:
//! the mark is only set (scripts/build_dataset/renormalize_db.py) on rows whose full computation of
//! their own INCHI, without m/z, gives back that same INCHI and those values; for the same input, the computation is
//! deterministic. Only for molecules whose result depends neither on the adduct nor on the m/z (no
//! mixture to desalt). Can be disabled: FRAGHUB_RDKIT_CACHE=0 (for comparison).

use pyo3::prelude::*;
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Once;
use std::time::{Duration, Instant};

#[cxx::bridge(namespace = "fraghub")]
mod ffi {
    #[derive(Default)]
    struct MolResult {
        has_inchi: bool,
        inchi: String,
        has_inchikey: bool,
        inchikey: String,
        has_smiles: bool,
        smiles: String,
        has_formula: bool,
        formula: String,
        has_exactmass: bool,
        exactmass: f64,
        has_averagemass: bool,
        averagemass: f64,
    }

    unsafe extern "C++" {
        include!("fraghub_rust/src/rdkit_native/shim.h");
        fn init_rdkit();
        fn process_single(
            clean_mol: &str,
            ptype: &str,
            precursormz: f64,
            has_mz: bool,
            adduct_known: bool,
            adduct_mult: i32,
            adduct_delta: f64,
            adduct_charge: i32,
        ) -> MolResult;
        fn exact_mass(mol: &str, is_inchi: bool) -> f64;
        fn set_time_limit(max_secs: f64);
        fn take_timed_out() -> bool;
        fn rdkit_version() -> String;
        fn inchi_to_inchikey(inchi: &str) -> String;
    }
}

static INIT: Once = Once::new();

/// Equivalent of Python's `str(x)` for a float (same digits, same notation).
pub fn py_float_str(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_string();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf".to_string() } else { "-inf".to_string() };
    }
    // Rust ({:?}) and Python (repr) both give the shortest number of digits that reads back
    // exactly the same value. Python writes in fixed notation if 1e-4 <= |x| < 1e16.
    let a = x.abs();
    if x == 0.0 || (1e-4..1e16).contains(&a) {
        let s = format!("{:?}", x);
        return if s.contains('e') { python_fixed(&s) } else { s };
    }
    let s = format!("{:e}", x);
    let (mant, exp) = s.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    format!("{}e{}{:02}", mant, if exp < 0 { '-' } else { '+' }, exp.abs())
}

fn python_fixed(sci: &str) -> String {
    let (mant, exp) = sci.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    let neg = mant.starts_with('-');
    let digits: String = mant.chars().filter(|c| c.is_ascii_digit()).collect();
    let point = 1 + exp;
    let mut out = String::new();
    if point <= 0 {
        out.push_str("0.");
        out.push_str(&"0".repeat((-point) as usize));
        out.push_str(&digits);
    } else if point as usize >= digits.len() {
        out.push_str(&digits);
        out.push_str(&"0".repeat(point as usize - digits.len()));
        out.push_str(".0");
    } else {
        out.push_str(&digits[..point as usize]);
        out.push('.');
        out.push_str(&digits[point as usize..]);
    }
    if neg { format!("-{out}") } else { out }
}

/// Same rule as Python's `str.strip()` for whitespace.
fn py_strip(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
}

/// `float(precursormz_str)` in Python (FragHub provides "" or a number formatted by Rust).
fn py_float(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok()
}

/// Computes one molecule (exact equivalent of the old `rdkit_worker.process_single`): (key, value).
pub fn process_single(clean_mol: &str, precursortype: &str, precursormz_str: &str) -> Vec<(&'static str, String)> {
    INIT.call_once(ffi::init_rdkit);
    let mz = py_float(precursormz_str);
    let ptype = py_strip(precursortype);
    // Adduct for desalting: parameters read from adduct_to_convert.csv (FragHub forms); failing that,
    // the C++ code looks in its own table.
    let (known, mult, delta, charge) = adduct_params(ptype).map_or((false, 0, 0.0, 0), |(n, d, z)| (true, n, d, z));
    let r = ffi::process_single(clean_mol, ptype, mz.unwrap_or(f64::NAN), mz.is_some(), known, mult, delta, charge);
    let mut out = Vec::with_capacity(6);
    if r.has_inchi { out.push(("INCHI", r.inchi)); }
    if r.has_inchikey { out.push(("INCHIKEY", r.inchikey)); }
    if r.has_smiles { out.push(("SMILES", r.smiles)); }
    if r.has_formula { out.push(("FORMULA", r.formula)); }
    if r.has_exactmass { out.push(("EXACTMASS", py_float_str(r.exactmass))); }
    if r.has_averagemass { out.push(("AVERAGEMASS", py_float_str(r.averagemass))); }
    out
}

/// Like `process_single`, with a time limit (in seconds) on the canonical tautomer search.
/// None if the time is exceeded: RDKit stopped the enumeration, the result is not kept.
/// Only used by the diagnostic mode of the re-normalization (FRAGHUB_RENORM_MAX_SECS).
pub fn process_single_limited(clean_mol: &str, precursortype: &str, precursormz_str: &str, max_secs: f64) -> Option<Vec<(&'static str, String)>> {
    INIT.call_once(ffi::init_rdkit);
    ffi::set_time_limit(max_secs);
    let out = process_single(clean_mol, precursortype, precursormz_str);
    let timed_out = ffi::take_timed_out();
    ffi::set_time_limit(0.0);
    if timed_out { None } else { Some(out) }
}

/// (n molecules, total mass difference, charge) of an adduct in FragHub format, from the tables
/// loaded from adduct_to_convert.csv. None if the adduct is not there.
fn adduct_params(ptype: &str) -> Option<(i32, f64, i32)> {
    if ptype.is_empty() { return None; }
    let state = crate::global_state::STATE.read().ok()?;
    let delta = state.adduct_massdiff_dict_pos.get(ptype).or_else(|| state.adduct_massdiff_dict_neg.get(ptype)).copied()?;
    let (n, z) = crate::adduct_mass_calculator::adduct_nmol_and_charge(ptype)?;
    Some((n as i32, delta, z as i32))
}

/// Exact mass of a molecule, same choice as the old Python version of
/// `missing_precursormz_re_calculation`: the InChI if it contains "InChI=", otherwise the SMILES if it is not empty.
/// `None` if the molecule cannot be read (Python: MolFromInchi / MolFromSmiles returns None).
pub fn exact_mass(inchi: &str, smiles: &str) -> Option<f64> {
    INIT.call_once(ffi::init_rdkit);
    let m = if !inchi.is_empty() && inchi.contains("InChI=") {
        ffi::exact_mass(inchi, true)
    } else if !smiles.is_empty() {
        ffi::exact_mass(smiles, false)
    } else {
        return None;
    };
    if m.is_nan() { None } else { Some(m) }
}

/// Check function callable from Python: `fraghub_rust.native_exact_mass(inchi, smiles)`.
/// Used to compare the C++ with RDKit Python's `Descriptors.ExactMolWt` (see scratch/).
#[pyfunction]
pub fn native_exact_mass(inchi: &str, smiles: &str) -> Option<f64> {
    exact_mass(inchi, smiles)
}

/// RDKit version in use (e.g. "2026.09.1").
pub fn rdkit_version() -> String {
    ffi::rdkit_version()
}

/// Database column that marks the rows reused as-is by the RDKit cache.
pub const RDKIT_VERSION_COLUMN: &str = "RDKIT_VERSION";

/// RDKit cache: results already computed in the internal database (see the top of the file).
pub struct DbCache<'a> {
    db: &'a crate::compound_db::CompoundDb,
    version: String,
    inchi: usize,
    smiles: usize,
    formula: usize,
    exact: usize,
    average: usize,
    marked: usize,
}

impl<'a> DbCache<'a> {
    /// None if the cache is disabled (FRAGHUB_RDKIT_CACHE=0) or if the database lacks the required columns
    /// (database without the RDKIT_VERSION mark: everything is computed, as before).
    pub fn new(db: &'a crate::compound_db::CompoundDb) -> Option<Self> {
        if std::env::var("FRAGHUB_RDKIT_CACHE").map_or(false, |v| v.trim() == "0") {
            return None;
        }
        Self::with_version(db, rdkit_version())
    }

    fn with_version(db: &'a crate::compound_db::CompoundDb, version: String) -> Option<Self> {
        Some(DbCache {
            db, version,
            inchi: db.column_id("INCHI")?,
            smiles: db.column_id("SMILES")?,
            formula: db.column_id("FORMULA")?,
            exact: db.column_id("EXACTMASS")?,
            average: db.column_id("AVERAGEMASS")?,
            marked: db.column_id(RDKIT_VERSION_COLUMN)?,
        })
    }

    /// Database result for this molecule (same form as `process_single`), or None: not an InChI, not
    /// in the database, row not marked for this RDKit version, row InChI different (down to the
    /// character), or missing value.
    pub fn get(&self, mol: &str) -> Option<Vec<(&'static str, String)>> {
        if !mol.starts_with("InChI=") {
            return None;
        }
        let key = ffi::inchi_to_inchikey(mol);
        if key.is_empty() {
            return None;
        }
        let loc = self.db.locate(&key)?;
        if self.db.value(loc, self.marked)? != self.version || self.db.value(loc, self.inchi)? != mol {
            return None;
        }
        let smiles = self.db.value(loc, self.smiles).filter(|s| !s.is_empty())?;
        let formula = self.db.value(loc, self.formula).filter(|s| !s.is_empty())?;
        let exact = self.db.value_f64(loc, self.exact)?;
        let average = self.db.value_f64(loc, self.average)?;
        Some(vec![
            ("INCHI", mol.to_string()),
            ("INCHIKEY", key),
            ("SMILES", smiles),
            ("FORMULA", formula),
            ("EXACTMASS", py_float_str(exact)),
            ("AVERAGEMASS", py_float_str(average)),
        ])
    }
}

/// Does the result depend on the adduct and the m/z? Only for a multi-component molecule with a readable
/// m/z: it is the only branch of process_single that uses them (desalting).
fn depends_on_precursor(clean_mol: &str, precursormz_str: &str) -> bool {
    has_several_components(clean_mol) && py_float(precursormz_str).is_some()
}

/// Multi-component molecule: SMILES or InChI with a ".", or InChI whose formula layer starts with
/// a multiplier. InChI writes components with the same formula as a single formula preceded by their count
/// (`InChI=1S/2C42H80NO10P/c…;…` for two isomers): there is then no dot. Previously, these mixtures were
/// computed only once, with the m/z of the first spectrum met (order varying from one run to the next).
fn has_several_components(clean_mol: &str) -> bool {
    if clean_mol.contains('.') {
        return true;
    }
    // Same rule as the C++ (process_single) to recognize an InChI: "InChI=" anywhere
    match clean_mol.find("InChI=") {
        Some(start) => clean_mol[start..]
            .split('/')
            .nth(1)
            .and_then(|formula| formula.chars().next())
            .map_or(false, |c| c.is_ascii_digit()),
        None => false,
    }
}

/// Computes all the molecules and returns the dictionary (see the top of the file).
/// The progress bar advances in number of input molecules (as before).
/// If `progress_callback` raises an exception (stop button), the computation stops and the error is returned.
/// `db`: internal database for the RDKit cache (None = everything is computed).
pub fn run_parallel(
    py: Python,
    mols_list: Vec<(String, String, String)>,
    progress_callback: Option<PyObject>,
    db: Option<&crate::compound_db::CompoundDb>,
) -> PyResult<HashMap<String, HashMap<String, String>>> {
    let total = mols_list.len();
    let db_cache = db.and_then(DbCache::new);
    let from_db = AtomicUsize::new(0);
    let units = AtomicUsize::new(0);
    let lookup = |m: &str| -> Option<Vec<(&'static str, String)>> {
        units.fetch_add(1, Ordering::Relaxed);
        let r = db_cache.as_ref()?.get(m)?;
        from_db.fetch_add(1, Ordering::Relaxed);
        Some(r)
    };
    let cache = compute_cache(
        mols_list,
        lookup,
        |done| {
            crate::stop::check()?; // stop requested (stop.rs)
            match &progress_callback {
                Some(cb) => cb.call1(py, (done,)).map(|_| ()),
                None => Ok(()),
            }
        },
        || py.allow_threads(|| std::thread::sleep(Duration::from_millis(100))),
    )?;
    if let Some(cb) = &progress_callback {
        cb.call1(py, (total,))?;
    }
    if db_cache.is_some() {
        println!("RDKit: {} molecules out of {} taken from the internal database (RDKit cache {})",
            from_db.load(Ordering::Relaxed), units.load(Ordering::Relaxed), rdkit_version());
    }
    Ok(cache)
}

/// Core of the computation, without Python: `tick(n)` is called regularly with the number of input
/// molecules processed (an error stops the computation); `wait()` waits between two calls.
/// `lookup(m)`: result already known (database RDKit cache), tried only for a molecule whose result
/// depends neither on the adduct nor on the m/z; None = compute.
fn compute_cache<E>(
    mols_list: Vec<(String, String, String)>,
    lookup: impl Fn(&str) -> Option<Vec<(&'static str, String)>> + Sync,
    mut tick: impl FnMut(usize) -> Result<(), E>,
    wait: impl Fn(),
) -> Result<HashMap<String, HashMap<String, String>>, E> {
    INIT.call_once(ffi::init_rdkit);

    // Computation units: one per molecule, except when the adduct and the m/z matter (fragment mixtures)
    let mut unit_index: HashMap<(&str, &str, &str), usize> = HashMap::new();
    let mut units: Vec<(&str, &str, &str)> = Vec::new();
    let mut weights: Vec<usize> = Vec::new();
    let mut unit_of: Vec<usize> = Vec::with_capacity(mols_list.len());
    for (m, pt, mz) in &mols_list {
        let key = if depends_on_precursor(m, mz) { (m.as_str(), pt.as_str(), mz.as_str()) } else { (m.as_str(), "", "") };
        let id = *unit_index.entry(key).or_insert_with(|| {
            units.push((m.as_str(), pt.as_str(), mz.as_str()));
            weights.push(0);
            units.len() - 1
        });
        weights[id] += 1;
        unit_of.push(id);
    }
    drop(unit_index);

    // Longest first (approximation of the difficulty), stable order otherwise
    let mut order: Vec<usize> = (0..units.len()).collect();
    order.sort_by(|&a, &b| units[b].0.len().cmp(&units[a].0.len()));

    let done = AtomicUsize::new(0);
    let cancel = AtomicBool::new(false);
    // Optional measurement (FRAGHUB_RDKIT_TIMING=<folder>): start and duration of each molecule, no effect on the results
    let timing_dir = std::env::var("FRAGHUB_RDKIT_TIMING").ok().filter(|d| !d.trim().is_empty());
    let t0 = Instant::now();
    let mut results: Vec<Option<Vec<(&'static str, String)>>> = Vec::new();
    let mut tick_error: Option<E> = None;

    std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            // Shared queue: `next` is the rank of the next molecule to compute in `order`.
            // One worker per rayon thread; each takes the next one as soon as it has finished its own.
            let next = AtomicUsize::new(0);
            let workers = rayon::current_num_threads().max(1);
            let computed: Vec<(usize, Vec<(&'static str, String)>, Timing)> = (0..workers)
                .into_par_iter()
                .flat_map_iter(|_| {
                    let mut mine = Vec::new();
                    while !cancel.load(Ordering::Relaxed) {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(&id) = order.get(i) else { break };
                        let (m, pt, mz) = units[id];
                        let start = t0.elapsed();
                        let known = if depends_on_precursor(m, mz) { None } else { lookup(m) };
                        let r = known.unwrap_or_else(|| process_single(m, pt, mz));
                        let duration = t0.elapsed() - start;
                        done.fetch_add(weights[id], Ordering::Relaxed);
                        mine.push((id, r, Timing { thread: rayon::current_thread_index().unwrap_or(usize::MAX), start, duration }));
                    }
                    mine
                })
                .collect();
            if let Some(dir) = &timing_dir {
                write_timing(dir, &order, &units, &weights, &computed);
            }
            let mut by_unit: Vec<Option<Vec<(&'static str, String)>>> = vec![None; units.len()];
            for (id, r, _) in computed {
                by_unit[id] = Some(r);
            }
            by_unit
        });
        // This thread (which is allowed to call Python) advances the bar
        let mut last = usize::MAX;
        while !worker.is_finished() {
            wait();
            let d = done.load(Ordering::Relaxed);
            // Also called without progress when a stop is requested (a long molecule no longer delays it)
            if (d != last || crate::stop::requested()) && tick_error.is_none() {
                last = d;
                if let Err(e) = tick(d) {
                    cancel.store(true, Ordering::Relaxed); // stop button: stop the computation
                    tick_error = Some(e);
                }
            }
        }
        match worker.join() {
            Ok(r) => results = r,
            Err(panic) => std::panic::resume_unwind(panic),
        }
    });
    if let Some(e) = tick_error {
        return Err(e);
    }

    // Same dictionary as the Python version: key "molecule|adduct|m/z"
    let mut cache = HashMap::with_capacity(mols_list.len());
    for ((m, pt, mz), id) in mols_list.iter().zip(unit_of) {
        let transforms: HashMap<String, String> = results[id]
            .as_ref()
            .map(|r| r.iter().map(|(k, v)| (k.to_string(), v.clone())).collect())
            .unwrap_or_default();
        cache.insert(format!("{}|{}|{}", m, pt, mz), transforms);
    }
    Ok(cache)
}

/// Measurement of one molecule: rayon thread, start and duration (since the start of the computation).
struct Timing {
    thread: usize,
    start: Duration,
    duration: Duration,
}

static TIMING_PASS: AtomicUsize = AtomicUsize::new(0);

/// Writes `<folder>/rdkit_timing_<date>_passN.tsv`: one row per computed molecule, in start order.
/// Columns: rank in the processing order, thread, start (s), duration (s), number of spectra that
/// use this result, text length, molecule. A write error is reported without stopping FragHub.
fn write_timing(dir: &str, order: &[usize], units: &[(&str, &str, &str)], weights: &[usize],
                computed: &[(usize, Vec<(&'static str, String)>, Timing)]) {
    use std::io::Write;
    let pass = TIMING_PASS.fetch_add(1, Ordering::Relaxed) + 1;
    let date = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let path = std::path::Path::new(dir).join(format!("rdkit_timing_{date}_pass{pass}.tsv"));
    let mut rank = vec![0usize; units.len()];
    for (r, &id) in order.iter().enumerate() {
        rank[id] = r;
    }
    let mut rows: Vec<&(usize, Vec<(&'static str, String)>, Timing)> = computed.iter().collect();
    rows.sort_by_key(|(_, _, t)| t.start);
    let write = || -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let mut f = std::io::BufWriter::new(std::fs::File::create(&path)?);
        writeln!(f, "# threads={} unites={}", rayon::current_num_threads(), units.len())?;
        writeln!(f, "rang\tthread\tdebut_s\tduree_s\tpoids\tlongueur\tmolecule")?;
        for (id, _, t) in rows {
            let m = units[*id].0.replace(&['\t', '\n', '\r'][..], " ");
            writeln!(f, "{}\t{}\t{:.6}\t{:.6}\t{}\t{}\t{}", rank[*id], t.thread, t.start.as_secs_f64(),
                     t.duration.as_secs_f64(), weights[*id], units[*id].0.len(), m)?;
        }
        f.flush()
    };
    match write() {
        Ok(()) => println!("[RDKIT_TIMING] {}", path.display()),
        Err(e) => eprintln!("[RDKIT_TIMING] cannot write ({}): {e}", path.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_written_like_python() {
        for (x, py) in [(12.0, "12.0"), (190.120509056, "190.120509056"), (0.0, "0.0"), (-0.0, "-0.0"),
                        (1e-5, "1e-05"), (1e16, "1e+16"), (1.5e-7, "1.5e-07"), (123456789012345.6, "123456789012345.6"),
                        (0.0001, "0.0001"), (591.1719292839999, "591.1719292839999"), (f64::NAN, "nan")] {
            assert_eq!(py_float_str(x), py, "{x}");
        }
    }

    #[test]
    fn adduct_and_mz_only_matter_for_readable_mixtures() {
        assert!(!depends_on_precursor("CCO", "100.0000"));
        assert!(!depends_on_precursor("CCO.Cl", ""));
        assert!(depends_on_precursor("CCO.Cl", "100.0000"));
        assert!(depends_on_precursor("CCO.Cl", "NaN")); // float("NaN") succeeds in Python
        // InChI: components separated by a dot in the formula, or with the same formula (multiplier)
        assert!(depends_on_precursor("InChI=1S/C20H24N2O2.H2O4S/c1/h1", "100.0"));
        assert!(depends_on_precursor("InChI=1S/2C42H80NO10P/c1-2;1-3/h1;1", "788.54"));
        assert!(!depends_on_precursor("InChI=1S/2C42H80NO10P/c1-2;1-3/h1;1", ""));
        assert!(!depends_on_precursor("InChI=1S/C2H6O/c1-2-3/h3H,2H2,1H3", "47.0491"));
        assert!(!depends_on_precursor("InChI=1S/H2O/h1H2", "19.0"));
        assert!(!depends_on_precursor("InChI=1S/C12H22O11/c13-1-4-6(16)8(18)9(19)11(21)22-4", "343.1"));
    }

    #[test]
    fn inchi_mixture_with_same_formula_computed_with_its_mz() {
        // Ethanol + dimethyl ether: same formula, the InChI of the mixture is written "2C2H6O" without a dot
        let inchi = process_single("CCO.COC", "", "").into_iter().find(|(k, _)| *k == "INCHI").unwrap().1;
        assert!(inchi.starts_with("InChI=1S/2C2H6O/") && !inchi.contains('.'), "{inchi}");
        // With an m/z, RDKit desalts: the result depends on the m/z, it must not be shared between spectra
        let formula = |mz: &str| process_single(&inchi, "[M+H]+", mz).into_iter().find(|(k, _)| *k == "FORMULA").unwrap().1;
        assert_eq!(formula("47.0491"), "C2H6O");
        assert_eq!(formula(""), "C4H12O2");
        assert!(depends_on_precursor(&inchi, "47.0491"));
        // Two spectra of this mixture, one with m/z, the other without: two computations, each with its own result
        let mols = vec![
            (inchi.clone(), "[M+H]+".to_string(), "".to_string()),
            (inchi.clone(), "[M+H]+".to_string(), "47.0491".to_string()),
        ];
        let cache = compute_cache(mols, |_| None, |_| Ok::<(), ()>(()), || std::thread::sleep(Duration::from_millis(5))).unwrap();
        assert_eq!(cache[&format!("{inchi}|[M+H]+|")]["FORMULA"], "C4H12O2");
        assert_eq!(cache[&format!("{inchi}|[M+H]+|47.0491")]["FORMULA"], "C2H6O");
    }

    #[test]
    fn single_computation_same_result_as_per_input_computation() {
        let mols = vec![
            ("CCO".to_string(), "[M+H]+".to_string(), "47.0491".to_string()),
            ("CCO".to_string(), "[M+Na]+".to_string(), "69.0311".to_string()),
            ("CCO".to_string(), "".to_string(), "".to_string()),
            ("CC(=O)[O-].[Na+]".to_string(), "[M+H]+".to_string(), "61.0284".to_string()),
            ("CC(=O)[O-].[Na+]".to_string(), "[M+Na]+".to_string(), "83.0104".to_string()),
            ("InChI=1S/C2H6O/c1-2-3/h3H,2H2,1H3".to_string(), "[M+H]+".to_string(), "".to_string()),
            ("pas une molécule".to_string(), "".to_string(), "".to_string()),
        ];
        let cache = compute_cache(mols.clone(), |_| None, |_| Ok::<(), ()>(()), || std::thread::sleep(Duration::from_millis(5))).unwrap();
        assert_eq!(cache.len(), mols.len());
        for (m, pt, mz) in &mols {
            let expected: HashMap<String, String> =
                process_single(m, pt, mz).into_iter().map(|(k, v)| (k.to_string(), v)).collect();
            assert_eq!(cache[&format!("{m}|{pt}|{mz}")], expected, "{m} {pt} {mz}");
        }
        assert!(cache["pas une molécule||"].is_empty());
    }

    #[test]
    fn exact_mass_computation() {
        // Ethanol C2H6O: 46.041864814 (RDKit)
        let m = exact_mass("", "CCO").unwrap();
        assert!((m - 46.041864814).abs() < 1e-6, "{m}");
        assert_eq!(exact_mass("InChI=1S/C2H6O/c1-2-3/h3H,2H2,1H3", "").unwrap(), m);
        assert_eq!(exact_mass("1S/C2H6O/c1-2-3", "CCO").unwrap(), m); // InChI without prefix: the SMILES is used
        assert_eq!(exact_mass("", "pas une molécule"), None);
        assert_eq!(exact_mass("InChI=1S/n'importe quoi", "CCO"), None); // like Python: no fallback to the SMILES
        assert_eq!(exact_mass("", ""), None);
    }

    #[test]
    fn timing_written_when_requested_without_changing_results() {
        let dir = std::env::temp_dir().join(format!("fraghub_timing_test_{}", std::process::id()));
        let mols: Vec<_> = ["CCO", "c1ccccc1O", "CC(=O)Nc1ccc(O)cc1"].iter()
            .map(|m| (m.to_string(), String::new(), String::new())).collect();
        let without = compute_cache(mols.clone(), |_| None, |_| Ok::<(), ()>(()), || std::thread::sleep(Duration::from_millis(2))).unwrap();
        std::env::set_var("FRAGHUB_RDKIT_TIMING", &dir);
        let with = compute_cache(mols, |_| None, |_| Ok::<(), ()>(()), || std::thread::sleep(Duration::from_millis(2))).unwrap();
        std::env::remove_var("FRAGHUB_RDKIT_TIMING");
        assert_eq!(without, with);
        // A file with the header and one row per molecule (other tests may write some in parallel)
        let ok = std::fs::read_dir(&dir).unwrap().any(|e| {
            let t = std::fs::read_to_string(e.unwrap().path()).unwrap();
            t.lines().nth(1) == Some("rang\tthread\tdebut_s\tduree_s\tpoids\tlongueur\tmolecule")
                && t.lines().count() == 5 && t.contains("\tCC(=O)Nc1ccc(O)cc1")
        });
        let _ = std::fs::remove_dir_all(&dir);
        assert!(ok);
    }

    #[test]
    fn stop_requested_during_computation() {
        let mols: Vec<_> = (0..2000).map(|i| (format!("C{}O", "C".repeat(i % 40)), String::new(), String::new())).collect();
        let r = compute_cache(mols, |_| None, |_| Err::<(), &str>("stop"), || std::thread::sleep(Duration::from_millis(1)));
        assert_eq!(r.unwrap_err(), "stop");
    }

    /// Small database passed through the re-normalization (so marked like the real one), loaded as in FragHub.
    fn marked_database(inchis: &[&str]) -> crate::compound_db::CompoundDb {
        use polars::prelude::*;
        let n = inchis.len();
        let df = DataFrame::new(vec![
            Series::new("INCHIKEY", (0..n).map(|i| format!("CLE{i}")).collect::<Vec<_>>()),
            Series::new("INCHI", inchis.to_vec()),
            Series::new("SMILES", vec![None::<&str>; n]),
            Series::new("FORMULA", vec![None::<&str>; n]),
            Series::new("EXACTMASS", vec![None::<f64>; n]),
            Series::new("AVERAGEMASS", vec![None::<f64>; n]),
            Series::new("NAME", vec!["nom"; n]),
        ]).unwrap();
        let (out, _) = crate::database_renormalization::renormalize_frame(&df).unwrap().unwrap();
        let mut db = crate::compound_db::CompoundDb::default();
        db.add_dataframe(out, "INCHIKEY");
        db
    }

    #[test]
    fn rdkit_cache_same_result_as_computation() {
        // Standard InChIs computed by RDKit (L-ornithine, steroid, iminol -> amide, ethanol)
        let inputs: Vec<String> = ["NCCC[C@H](N)C(=O)O", "C[C@]12CC[C@H]3[C@@H](CCC4=CC(=O)CC[C@]43C)[C@@H]1CC[C@@H]2O",
                                    "CC(O)=NCC(=O)O", "CCO"]
            .iter().map(|s| get(&process_single(s, "", ""), "INCHI").to_string()).collect();
        // Acetate (charged InChI): neutralized by the computation, the InChI changes -> row not marked, never reused
        let acetate = "InChI=1S/C2H4O2/c1-2(3)4/h1H3,(H,3,4)/p-1";
        let mut all: Vec<&str> = inputs.iter().map(|s| s.as_str()).collect();
        all.push(acetate);
        let db = marked_database(&all);
        let cache = DbCache::with_version(&db, rdkit_version()).unwrap();
        for m in &inputs {
            // Exactly what the computation gives, whatever the adduct and the m/z
            assert_eq!(cache.get(m), Some(process_single(m, "[M+H]+", "100.0")), "{m}");
        }
        assert_eq!(cache.get(acetate), None);
        assert_eq!(cache.get("CCO"), None);                                   // not an InChI
        assert_eq!(cache.get("InChI=1S/C3H8O/c1-2-3-4/h4H,2-3H2,1H3"), None); // propanol: not in the database
        // Other RDKit version: nothing is reused
        assert_eq!(DbCache::with_version(&db, "1900.01.1".into()).unwrap().get(&inputs[0]), None);
        // Database without the mark (old database): no cache
        let mut old_db = crate::compound_db::CompoundDb::default();
        {
            use polars::prelude::*;
            old_db.add_dataframe(DataFrame::new(vec![
                Series::new("INCHIKEY", &["A"]), Series::new("INCHI", &[inputs[0].as_str()])]).unwrap(), "INCHIKEY");
        }
        assert!(DbCache::with_version(&old_db, rdkit_version()).is_none());

        // Full computation with and without cache: identical dictionaries (including a salt, always computed)
        let mut mols: Vec<(String, String, String)> = inputs.iter().map(|m| (m.clone(), "[M+H]+".to_string(), "150.0".to_string())).collect();
        mols.push((acetate.to_string(), "".to_string(), "".to_string()));
        mols.push(("InChI=1S/C5H14N4.H2O4S/c6-3-1-2-4-9-5(7)8;1-5(2,3)4/h1-4,6H2,(H4,7,8,9);(H2,1,2,3,4)".to_string(), "[M+H]+".to_string(), "131.13".to_string()));
        let reused = AtomicUsize::new(0);
        let with = compute_cache(mols.clone(), |m| { let r = cache.get(m); if r.is_some() { reused.fetch_add(1, Ordering::Relaxed); } r },
                                 |_| Ok::<(), ()>(()), || std::thread::sleep(Duration::from_millis(2))).unwrap();
        let without = compute_cache(mols, |_| None, |_| Ok::<(), ()>(()), || std::thread::sleep(Duration::from_millis(2))).unwrap();
        assert_eq!(with, without);
        assert_eq!(reused.load(Ordering::Relaxed), inputs.len());
    }

    fn get<'a>(out: &'a [(&'static str, String)], k: &str) -> &'a str {
        out.iter().find(|x| x.0 == k).map(|x| x.1.as_str()).unwrap_or("")
    }

    #[test]
    fn inchikey_computed_before_tautomer_stereo_kept() {
        // L-ornithine: previously, the canonical tautomer erased the stereo (key ...-UHFFFAOYSA-N)
        let out = process_single("NCCC[C@H](N)C(=O)O", "[M+H]+", "133.0972");
        assert_eq!(get(&out, "INCHIKEY"), "AHLPHDHHMVZTML-BYPYZUCNSA-N");
        assert_eq!(get(&out, "SMILES"), "NCCC[C@H](N)C(=O)O");
    }

    #[test]
    fn tautomer_that_changes_molecule_ignored_for_smiles() {
        // Steroid enone: RDKit moved the double bond (another compound). Key and SMILES of the molecule read.
        let smi = "C[C@]12CC[C@H]3[C@@H](CCC4=CC(=O)CC[C@]43C)[C@@H]1CC[C@@H]2O";
        let out = process_single(smi, "[M+H]+", "289.2162");
        assert_eq!(get(&out, "INCHIKEY"), "MUMGGOZAMZWBJJ-VIUKOLAESA-N");
        assert_eq!(get(&out, "SMILES"), smi);
    }

    #[test]
    fn tautomer_between_heteroatoms_normalizes_smiles() {
        // Iminol -> amide: same standard InChI, the SMILES is written in the normalized form
        let a = process_single("CC(O)=NCC(=O)O", "", "");
        let b = process_single("CC(=O)NCC(=O)O", "", "");
        assert_eq!(get(&a, "SMILES"), "CC(=O)NCC(=O)O");
        assert_eq!(get(&a, "SMILES"), get(&b, "SMILES"));
        assert_eq!(get(&a, "INCHIKEY"), get(&b, "INCHIKEY"));
    }

    #[test]
    fn salt_written_as_inchi_desalted() {
        // Agmatine sulfate (two-component InChI), measured as [M+H]+ at m/z 131.13: the agmatine is kept
        let inchi = "InChI=1S/C5H14N4.H2O4S/c6-3-1-2-4-9-5(7)8;1-5(2,3)4/h1-4,6H2,(H4,7,8,9);(H2,1,2,3,4)";
        let out = process_single(inchi, "[M+H]+", "131.13");
        assert_eq!(get(&out, "INCHIKEY"), "QYPPJABKJHAVHS-UHFFFAOYSA-N");
        assert_eq!(get(&out, "FORMULA"), "C5H14N4");
        // Without precursor m/z: no desalting (unchanged behavior)
        let out = process_single(inchi, "[M+H]+", "");
        assert!(get(&out, "FORMULA").contains('S'));
    }
}

