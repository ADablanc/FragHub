// src/loaders/mod.rs
//! Reads input files, one reader per format: each reader splits the file into
//! raw spectra (texts), which are then analysed by the parsers (parsers module: msp_parser.rs, mgf_parser.rs, json_parser.rs).
//! - `json_loader.rs`  : JSON array (GNPS format);
//! - `jsonl_loader.rs` : JSONL (one JSON spectrum per line);
//! - `msp_loader.rs`   : MSP;
//! - `mgf_loader.rs`   : MGF.
//! (CSV is read and parsed in a single step, in parsers/csv_parser.rs.)

use pyo3::prelude::*;
use sha2::{Sha256, Digest};

mod json_loader;
mod jsonl_loader;
mod msp_loader;
mod mgf_loader;

pub use json_loader::load_spectrum_list_json;
pub use jsonl_loader::load_spectrum_list_json_2;
pub use msp_loader::load_spectrum_list_from_msp;
pub use mgf_loader::load_spectrum_list_from_mgf;

/// Keys added by the JSON / JSONL readers at the start of each spectrum: file name and file hash.
/// Separate prefix so they can never be confused with a key of the file (previously: "filename" and "filehash",
/// overwritten by a "filename" key present in the spectrum).
pub const INJECTED_PREFIX: &str = "__fraghub_";
pub const INJECTED_FILENAME: &str = "__fraghub_filename";
pub const INJECTED_FILEHASH: &str = "__fraghub_filehash";

/// Gets the size of a file in bytes, converts it to a string, and returns the SHA-256 hash.
///
/// For a Python developer: the `#[pyfunction]` macro tells PyO3 that this Rust
/// function must be compiled and exposed as a function callable directly from Python.
///
/// # Arguments
/// * `file_path` (&str) : Path of the file.
///
/// # Returns
/// * `String` : SHA-256 hash of the file size.
#[pyfunction]
pub fn generate_file_hash(file_path: &str) -> String {
    if let Ok(metadata) = std::fs::metadata(file_path) {
        let size = metadata.len().to_string();
        let mut hasher = Sha256::new();
        hasher.update(size.as_bytes());
        format!("{:x}", hasher.finalize())
    } else {
        format!("Error: File not found at {}", file_path)
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    /// Python interpreter for tests: the readers take the `Python` token (progress bars), even when
    /// no callback is given.
    pub fn with_py<R>(f: impl FnOnce(pyo3::Python) -> R) -> R {
        pyo3::prepare_freethreaded_python();
        pyo3::Python::with_gil(f)
    }

    /// Test-specific temporary file (one folder per process and per test name)
    pub fn temp_file(test: &str, name: &str, content: &[u8]) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("fraghub_{}_{}", test, std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join(name);
        std::fs::write(&p, content).unwrap();
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::test_support::{temp_file, with_py};

    #[test]
    fn file_hash_depends_on_size() {
        // SHA-256 of the size as text ("5"), not of the content: two files of the same size have the same hash
        let a = temp_file("hash", "a.msp", b"abcde");
        let b = temp_file("hash", "b.msp", b"vwxyz");
        let expected = format!("{:x}", Sha256::digest(b"5"));
        assert_eq!(generate_file_hash(a.to_str().unwrap()), expected);
        assert_eq!(generate_file_hash(b.to_str().unwrap()), expected);
        assert!(generate_file_hash("/chemin/absent.msp").starts_with("Error: File not found"));
    }

    #[test]
    fn mgf_one_text_per_spectrum_with_name_and_hash() {
        let p = temp_file("mgf", "lib.mgf", b"BEGIN IONS\nTITLE=A\nPEPMASS=100.5\n50 1\n\n60 2\nEND IONS\n\nBEGIN IONS\nTITLE=B\n70 3\nEND IONS\n");
        let hash = generate_file_hash(p.to_str().unwrap());
        let out = with_py(|py| load_spectrum_list_from_mgf(py, p.to_str().unwrap(), None, None, None, None)).unwrap();
        assert_eq!(out.len(), 2);
        // empty line between peaks skipped: the following peaks are no longer lost
        assert_eq!(out[0], format!("FILENAME=lib.mgf\nFILEHASH={hash}\nBEGIN IONS\nTITLE=A\nPEPMASS=100.5\n50 1\n60 2"));
        assert!(out[1].ends_with("TITLE=B\n70 3"));
    }

    #[test]
    fn jsonl_one_line_per_spectrum() {
        let p = temp_file("jsonl", "lib.jsonl", b"{\"name\": \"A\"}\n\n   \n{\"name\": \"B\", \"peaks\": [[1, 2]]}\nligne qui n'est pas un objet\n");
        let hash = generate_file_hash(p.to_str().unwrap());
        let out = with_py(|py| load_spectrum_list_json_2(py, p.to_str().unwrap(), None, None, None, None)).unwrap();
        assert_eq!(out, vec![
            format!("{{\"{INJECTED_FILENAME}\":\"lib.jsonl\",\"{INJECTED_FILEHASH}\":\"{hash}\",\"name\": \"A\"}}"),
            format!("{{\"{INJECTED_FILENAME}\":\"lib.jsonl\",\"{INJECTED_FILEHASH}\":\"{hash}\",\"name\": \"B\", \"peaks\": [[1, 2]]}}"),
        ]);
    }

    #[test]
    fn json_array_top_level_objects() {
        // escaped braces and quotes inside strings, nested objects: only the array's objects count
        let content = br#"[
  {"name": "A {pas une accolade}", "c": "guillemet \" puis }", "sous": {"x": 1}},
  {"name": "B"}
]"#;
        let p = temp_file("json", "lib.json", content);
        let out = with_py(|py| load_spectrum_list_json(py, p.to_str().unwrap(), None, None, None, None)).unwrap();
        assert_eq!(out.len(), 2);
        let first: serde_json::Value = serde_json::from_str(&out[0]).unwrap();
        assert_eq!(first["name"], "A {pas une accolade}");
        assert_eq!(first["c"], "guillemet \" puis }");
        assert_eq!(first["sous"]["x"], 1);
        assert_eq!(first[INJECTED_FILENAME], "lib.json");
        let second: serde_json::Value = serde_json::from_str(&out[1]).unwrap();
        assert_eq!(second["name"], "B");
    }

    #[test]
    fn stop_requested_while_reading() {
        let p = temp_file("stop", "lib.mgf", b"BEGIN IONS\n50 1\nEND IONS\n");
        let _only = crate::stop::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::stop::reset_stop();
        crate::stop::request();
        let r = with_py(|py| load_spectrum_list_from_mgf(py, p.to_str().unwrap(), None, None, None, None));
        crate::stop::reset_stop();
        assert!(r.is_err());
    }
}
