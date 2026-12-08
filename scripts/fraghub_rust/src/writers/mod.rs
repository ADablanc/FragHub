// src/writers/mod.rs
//! Writing of the FragHub output files, one file per format:
//! - `csv_writer.rs`  : CSV files (CSV/POS, CSV/NEG);
//! - `json_writer.rs` : JSON files (JSON/POS, JSON/NEG);
//! - `msp_writer.rs`  : MSP files (MSP/POS, MSP/NEG), text of each spectrum built by spectra_to_msp.rs;
//! - `mzspeclib_sender.rs` : mzSpecLib files (mzSpecLib/POS, mzSpecLib/NEG): the spectra are sent in
//!   batches to Python (scripts/mzspeclib_converter.py), which writes them with the mzspeclib library.

mod csv_writer;
mod json_writer;
mod msp_writer;
mod mzspeclib_sender;

pub use csv_writer::writting_csv_processing;
pub use json_writer::writting_json_processing;
pub use msp_writer::writting_msp_processing;
pub use mzspeclib_sender::sending_mzspeclib_processing;

// ---------------------------------------------------------------------------------------------
// Writing a CSV or JSON file: formatting IN PARALLEL, writing IN ORDER.
//
// Before, each file was written by a single thread (parallelism was done file by
// file): POS_LC, which holds most of the spectra, kept a single core busy while the
// others waited. Now the spectra of a file are split into batches; each batch
// is formatted by a thread into a memory buffer, then the buffers are written in order.
// The formatting of a row is EXACTLY the former one (same functions): identical files.
// ---------------------------------------------------------------------------------------------

/// Number of spectra formatted per batch (one batch = one task for a thread).
pub(super) const WRITE_CHUNK: usize = 2000;
/// Number of batches formatted before writing to disk (limits the memory used).
pub(super) const WRITE_CHUNKS_PER_ROUND: usize = 64;

/// Test spectrum set shared by the tests of the different formats.
#[cfg(test)]
pub(crate) mod test_data {
    use crate::spectrum::Spectrum;
    use std::collections::HashMap;
    use std::fs;

    pub(crate) fn dataset(n: usize, seed: u64) -> (Vec<String>, Vec<Spectrum>) {
        let cols: Vec<String> = ["NAME", "PRECURSORMZ", "MSLEVEL", "RT", "COMMENT", "SMILES", "NUM PEAKS", "PEAKS_LIST", "TREE_X"].iter().map(|s| s.to_string()).collect();
        let mut x = seed;
        let mut rnd = || { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x };
        let mut specs = Vec::new();
        for i in 0..n {
            let mut m = HashMap::new();
            m.insert("NAME".into(), match i % 5 { 0 => format!("nom;avec;points-virgules {i}"), 1 => format!("nom \"guillemets\" {i}"), 2 => format!("ligne\nsuivante {i}"), 3 => "nan".into(), _ => format!("Composé é {i}") });
            m.insert("PRECURSORMZ".into(), format!("{}", (rnd() % 100000) as f64 / 97.0));
            m.insert("MSLEVEL".into(), if i % 7 == 0 { "MS2".into() } else { "2".into() });
            if i % 3 != 0 { m.insert("RT".into(), format!("{:.3}", (rnd() % 1000) as f64 / 7.0)); }
            m.insert("COMMENT".into(), if i % 4 == 0 { String::new() } else { format!("c{i}") });
            m.insert("SMILES".into(), "CC(=O)O".into());
            let np = (rnd() % 12) as usize;
            let peaks: Vec<(f64, f64)> = (0..np).map(|k| (50.0 + k as f64 * 13.371 + (rnd() % 1000) as f64 / 1e4, (rnd() % 1000) as f64 / 999.0)).collect();
            m.insert("NUM PEAKS".into(), np.to_string());
            if i % 6 == 0 && np > 0 {
                // de novo annotated peaks (format with formulas)
                m.insert("PEAKS_LIST".into(), peaks.iter().map(|p| format!("{} {} C2H3O+", p.0, p.1)).collect::<Vec<_>>().join("\n"));
            } else if i % 6 == 1 {
                m.insert("PEAKS_LIST".into(), peaks.iter().map(|p| format!("{:.8} {:.8}", p.0, p.1)).collect::<Vec<_>>().join("\n"));
            }
            specs.push(Spectrum { metadata: m, peaks });
        }
        (cols, specs)
    }

    pub(crate) fn test_dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("fraghub_writers_{}_{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }
}
