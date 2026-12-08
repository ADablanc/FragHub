// src/writers/msp_writer.rs
//! Writing of the MSP files: the text of each spectrum (spectra_to_msp::msp_text) is built IN PARALLEL in
//! batches and written IN ORDER, as for CSV and JSON. Before, the text of all spectra was prepared
//! at once and then kept in memory until the end of the writing (several GB on a full database); the resulting
//! files are identical.
use pyo3::prelude::*;
use crate::spectrum::Spectrum;
use std::borrow::Borrow;
use crate::spectra_to_msp::msp_text;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use rayon::prelude::*;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;

use super::{WRITE_CHUNK, WRITE_CHUNKS_PER_ROUND};

/// Writes the MSP files (MSP/POS, MSP/NEG), one per spectrum table.
///
/// # Arguments
/// * `py` (Python): GIL access token.
/// * `libs` (&Libraries): the 12 libraries; written into 8 files, DI with LC (Libraries::output_tables).
/// * `output_directory` (&str): target folder.
/// * `update` (bool): flag telling whether to overwrite or append to the existing file.
/// * `progress_callback`, `total_items_callback`, `prefix_callback`, `item_type_callback`: UI callbacks.
///
/// # Returns
/// * `PyResult<()>`: success or IO error.
#[allow(clippy::too_many_arguments)]
pub fn writting_msp_processing(
    py: Python, libs: &crate::splitter::Libraries, output_directory: &str, update: bool, progress_callback: Option<PyObject>, total_items_callback: Option<PyObject>, prefix_callback: Option<PyObject>, item_type_callback: Option<PyObject>,
) -> PyResult<()> {

    // Direct injection (DI) written with LC: no DI file (the report keeps LC and DI separate)
    let out = libs.output_tables();
    let tasks: Vec<(&[&Spectrum], &str, &str)> = vec![
        (&out.pos_lc, "POS_LC.msp", "POS"),
        (&out.pos_lc_insilico, "POS_LC_insilico.msp", "POS"),
        (&out.pos_gc, "POS_GC.msp", "POS"),
        (&out.pos_gc_insilico, "POS_GC_insilico.msp", "POS"),
        (&out.neg_lc, "NEG_LC.msp", "NEG"),
        (&out.neg_lc_insilico, "NEG_LC_insilico.msp", "NEG"),
        (&out.neg_gc, "NEG_GC.msp", "NEG"),
        (&out.neg_gc_insilico, "NEG_GC_insilico.msp", "NEG"),
    ];

    let total_items: usize = tasks.iter().map(|(list, _, _)| list.len()).sum();
    if total_items == 0 { return Ok(()); }

    if let Some(cb) = &prefix_callback { cb.call1(py, ("Writing MSP files:",))?; }
    if let Some(cb) = &item_type_callback { cb.call1(py, ("spectra",))?; }
    if let Some(cb) = &total_items_callback { cb.call1(py, (total_items, 0))?; }

    let global_processed = Arc::new(AtomicUsize::new(0));
    // Bytes written to disk, sent with the number of spectra: shown in MB / GB and MB/s / GB/s
    let global_bytes = Arc::new(AtomicU64::new(0));
    let progress_cb = progress_callback.clone();

    let results: Vec<Result<(), String>> = py.allow_threads(|| {
        tasks.par_iter().map(|(data_list, filename, mode)| {
            if data_list.is_empty() { return Ok(()); }

            let path_dir = Path::new(output_directory).join("MSP").join(mode);
            fs::create_dir_all(&path_dir).map_err(|e| e.to_string())?;
            let file_path = path_dir.join(filename);

            write_msp_file(*data_list, &file_path, update, &|n, b| {
                let current = global_processed.fetch_add(n, Ordering::Relaxed) + n;
                let bytes = global_bytes.fetch_add(b, Ordering::Relaxed) + b;
                if let Some(ref cb) = progress_cb {
                    Python::with_gil(|py| { let _ = cb.call1(py, (current, bytes)); });
                }
            })
        }).collect()
    });

    for res in results {
        if let Err(e) = res { return Err(crate::stop::io_error(e)); }
    }

    if let Some(cb) = &progress_callback { cb.call1(py, (total_items, global_bytes.load(Ordering::Relaxed)))?; }
    Ok(())
}

/// Writes (or extends in update mode) an MSP file: each spectrum, followed by an empty line.
/// `progress(n, bytes)` after n spectra written (and the corresponding bytes).
pub(crate) fn write_msp_file<S: Borrow<Spectrum> + Sync>(
    data_list: &[S],
    file_path: &Path,
    update: bool,
    progress: &(dyn Fn(usize, u64) + Sync),
) -> Result<(), String> {
    // Recorded before writing: restored as before if the run stops (output_guard.rs)
    crate::output_guard::prepare(file_path, update && file_path.exists()).map_err(|e| e.to_string())?;
    let file = OpenOptions::new().write(true).create(true).append(update).truncate(!update).open(file_path).map_err(|e| e.to_string())?;
    let mut file = std::io::BufWriter::with_capacity(1 << 20, file);
    let round_size = WRITE_CHUNK * WRITE_CHUNKS_PER_ROUND;
    for round in data_list.chunks(round_size) {
        crate::stop::check_str()?; // stop requested (stop.rs)
        let buffers: Vec<Vec<u8>> = round.par_chunks(WRITE_CHUNK).map(|chunk| {
            let mut out = Vec::with_capacity(chunk.len() * 4096);
            for spec in chunk {
                out.extend_from_slice(msp_text(spec.borrow()).as_bytes());
                out.extend_from_slice(b"\n\n");
            }
            out
        }).collect();
        let mut round_bytes = 0u64;
        for buf in buffers {
            round_bytes += buf.len() as u64;
            file.write_all(&buf).map_err(|e| e.to_string())?;
        }
        progress(round.len(), round_bytes);
    }
    file.flush().map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::test_data::{dataset, test_dir};

    // Old writing: texts of all spectra prepared first, then written one by one.
    fn old_msp(data_list: &[Spectrum], file_path: &Path, update: bool) {
        let texts: Vec<String> = data_list.iter().map(msp_text).collect();
        let mut file = OpenOptions::new().write(true).create(true).append(update).truncate(!update).open(file_path).unwrap();
        for spec_str in &texts {
            file.write_all(spec_str.as_bytes()).unwrap();
            file.write_all(b"\n\n").unwrap();
        }
        file.flush().unwrap();
    }

    #[test]
    fn msp_identical_to_old_writing() {
        let d = test_dir("msp");
        for &n in &[1usize, 2, 1999, 2000, 2001, 2000 * 64 + 3] {
            let (_cols, specs) = dataset(n, 11 + n as u64);
            let (a, b) = (d.join(format!("a{n}.msp")), d.join(format!("b{n}.msp")));
            old_msp(&specs, &a, false);
            write_msp_file(&specs, &b, false, &|_, _| {}).unwrap();
            // update mode: append at the end
            old_msp(&specs[..(n / 2).max(1)], &a, true);
            write_msp_file(&specs[..(n / 2).max(1)], &b, true, &|_, _| {}).unwrap();
            assert!(fs::read(&a).unwrap() == fs::read(&b).unwrap(), "MSP differs for n = {n}");
        }
        let _ = fs::remove_dir_all(&d);
    }
}
