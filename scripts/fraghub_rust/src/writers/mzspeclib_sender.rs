// src/writers/mzspeclib_sender.rs
//! mzSpecLib output: the spectra of each library (POS_LC, NEG_LC...) are sent in batches to a
//! Python object (`scripts/mzspeclib_converter.py`, class `MzSpecLibSink`), which translates them into terms of the
//! PSI-MS vocabulary and has them written by the `mzspeclib` library, in parallel.
//!
//! Each spectrum is sent as the JSON text of a FragHub spectrum: same field names and same
//! values as in the JSON output (`json_writer::json_map`). No intermediate file: only one batch at
//! a time is in memory on the Python side (plus those being converted, a number limited by Python).
use pyo3::prelude::*;
use rayon::prelude::*;
use crate::spectrum::Spectrum;
use std::path::Path;

use super::json_writer::json_map;

/// Number of spectra per batch sent to Python (one batch = one task of a conversion process).
pub(super) const SEND_CHUNK: usize = 1000;

/// Sends the spectra of the eight libraries to `sink`:
/// `sink.begin(path, name, update, FragHub version)`, then `sink.add(list of JSON texts)` per batch, then `sink.end()`.
/// The written file is `<output>/mzSpecLib/<POS|NEG>/<name>.mzSpecLib.json` (same names as before).
/// `check_stop` is called between two batches (stop button).
#[allow(clippy::too_many_arguments)]
pub fn sending_mzspeclib_processing(
    py: Python, update: bool, libs: &crate::splitter::Libraries, ordered_columns: &[String], output_directory: &str, sink: &PyObject, check_stop: &dyn Fn() -> PyResult<()>, progress_callback: Option<PyObject>, total_items_callback: Option<PyObject>, prefix_callback: Option<PyObject>, item_type_callback: Option<PyObject>,
) -> PyResult<()> {
    // Direct injection (DI) written with LC: no DI file (the report keeps LC and DI separate)
    let out = libs.output_tables();
    let tasks: [(&[&Spectrum], &str, &str); 8] = [
        (&out.pos_lc, "POS_LC", "POS"),
        (&out.pos_lc_insilico, "POS_LC_insilico", "POS"),
        (&out.pos_gc, "POS_GC", "POS"),
        (&out.pos_gc_insilico, "POS_GC_insilico", "POS"),
        (&out.neg_lc, "NEG_LC", "NEG"),
        (&out.neg_lc_insilico, "NEG_LC_insilico", "NEG"),
        (&out.neg_gc, "NEG_GC", "NEG"),
        (&out.neg_gc_insilico, "NEG_GC_insilico", "NEG"),
    ];
    let total_items: usize = tasks.iter().map(|(list, _, _)| list.len()).sum();
    if total_items == 0 { return Ok(()); }

    if let Some(cb) = &prefix_callback { cb.call1(py, ("Writing mzSpecLib files:",))?; }
    if let Some(cb) = &item_type_callback { cb.call1(py, ("spectra",))?; }
    if let Some(cb) = &total_items_callback { cb.call1(py, (total_items, 0))?; }

    let mut done = 0usize;
    // Bytes written: Python writes the files, so their size on disk is watched (what they
    // have gained since the start of their writing). Sent with the number of spectra: shown in MB/s, GB/s.
    let size_of = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let mut finished_bytes = 0u64;
    for (data_list, name, mode) in tasks.iter() {
        if data_list.is_empty() { continue; }
        let file_path = Path::new(output_directory).join("mzSpecLib").join(mode).join(format!("{name}.mzSpecLib.json"));
        let initial_size = size_of(&file_path);
        if let Some(cb) = &prefix_callback { cb.call1(py, (format!("Writing {name}.mzSpecLib.json to disk..."),))?; }
        sink.call_method1(py, "begin", (file_path.to_string_lossy().to_string(), *name, update, env!("CARGO_PKG_VERSION")))?;
        for chunk in data_list.chunks(SEND_CHUNK) {
            if let Err(e) = check_stop() {
                let _ = sink.call_method0(py, "abort");
                return Err(e);
            }
            // Parallel formatting, without the GIL; compact text (Python reads it back with json.loads)
            let texts: Vec<String> = py.allow_threads(|| {
                chunk.par_iter().map(|spec| serde_json::Value::Object(json_map(spec, ordered_columns)).to_string()).collect()
            });
            sink.call_method1(py, "add", (texts,))?;
            done += chunk.len();
            let bytes = finished_bytes + size_of(&file_path).saturating_sub(initial_size);
            if let Some(cb) = &progress_callback { cb.call1(py, (done, bytes))?; }
        }
        sink.call_method0(py, "end")?;
        finished_bytes += size_of(&file_path).saturating_sub(initial_size);
    }
    if let Some(cb) = &progress_callback { cb.call1(py, (total_items, finished_bytes))?; }
    Ok(())
}
