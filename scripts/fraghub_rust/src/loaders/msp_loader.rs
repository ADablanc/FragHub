// src/loaders/msp_loader.rs
//! Reads MSP files.
use pyo3::prelude::*;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::time::{Duration, Instant};
use regex::Regex;
use once_cell::sync::Lazy;

use super::generate_file_hash;

/// Peak line: two numbers separated by spaces, a tab or ":" (possibly followed by an
/// annotation or other peaks in NIST format).
static PEAK_LINE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^-?\d+(?:[.,]\d+)?(?:[Ee][+-]?\d+)?(?:[ \t]+|:)-?\d+").unwrap());

/// Groups the blocks of lines (separated by empty lines) into spectra.
///
/// A block that contains ONLY peak lines is the continuation of the previous spectrum: some files
/// (e.g. MoNA, MoNA_0015754) put an empty line between peaks. Previously, the spectrum stopped at the first
/// empty line (losing its other peaks) and each following peak became a bogus spectrum, rejected. A file
/// without this defect gives exactly the same spectra as before.
#[derive(Default)]
struct BlockJoiner {
    pending: String,
}

impl BlockJoiner {
    /// Receives the block that just ended (and empties it); returns the previous spectrum if it is complete.
    fn push(&mut self, body: &mut String) -> Option<String> {
        if body.is_empty() {
            return None;
        }
        if !self.pending.is_empty() && body.split('\n').all(|l| PEAK_LINE.is_match(l)) {
            self.pending.push('\n');
            self.pending.push_str(body);
            body.clear();
            return None;
        }
        let done = (!self.pending.is_empty()).then(|| std::mem::take(&mut self.pending));
        std::mem::swap(&mut self.pending, body);
        body.clear();
        done
    }

    /// Last spectrum of the file.
    fn finish(self) -> Option<String> {
        (!self.pending.is_empty()).then_some(self.pending)
    }
}

// ----------------------------------------------------------------------
// MSP FORMAT
// ----------------------------------------------------------------------
/// Builds the final text of an MSP spectrum: FILENAME/FILEHASH header + spectrum lines.
///
/// Old method: "FILENAME: <name>\n<lines>\n" was written, then a regex replaced that
/// first line with `replacement`, then `trim_end()`. Since the first line is always the one
/// just written, `replacement` can be written directly: same text, without scanning
/// the whole spectrum or copying it three times.
/// Exception: if the name contains '$' (interpreted by Regex::replace as a capture group)
/// or a line break, the old method is kept to get exactly the same text.
fn assemble_msp_spectrum(filename: &str, replacement: &str, re: &Regex, body: &str) -> String {
    if filename.contains('$') || filename.contains('\n') {
        let spectrum = format!("FILENAME: {}\n{}\n", filename, body);
        return re.replace(&spectrum, replacement).trim_end().to_string();
    }
    let mut s = String::with_capacity(replacement.len() + body.len() + 1);
    s.push_str(replacement);
    s.push_str(body);
    s.push('\n');
    let len = s.trim_end().len();
    s.truncate(len);
    s
}

/// RUST NATIVE MSP LOADER
///
/// # Arguments
/// * `py` (Python) : Token PyO3.
/// * `msp_file_path` (&str) : Path to the MSP file.
/// * `progress_callback` (Option<PyObject>) : Callback for progress in bytes read.
/// * `total_items_callback` (Option<PyObject>) : Callback for the total size in bytes.
/// * `prefix_callback` (Option<PyObject>) : Prefix callback.
/// * `item_type_callback` (Option<PyObject>) : Item type callback ("bytes").
///
/// # Returns
/// * `PyResult<Vec<String>>` : A list of raw spectra as strings.
pub fn load_spectrum_list_from_msp(
    py: Python,
    msp_file_path: &str,
    progress_callback: Option<PyObject>,
    total_items_callback: Option<PyObject>,
    prefix_callback: Option<PyObject>,
    item_type_callback: Option<PyObject>,
) -> PyResult<Vec<String>> {
    let file_hash = generate_file_hash(msp_file_path);
    let path = Path::new(msp_file_path);
    let filename = path.file_name().unwrap_or_default().to_string_lossy().to_string();

    let total_bytes = std::fs::metadata(msp_file_path).map(|m| m.len()).unwrap_or(0);
    // Progress in bytes: the interface and the command line show it in MB / GB and MB/s / GB/s
    let total_size = std::cmp::max(1, total_bytes);

    if let Some(cb) = &total_items_callback { let _ = cb.call1(py, (total_size, 0)); }
    if let Some(cb) = &prefix_callback { let _ = cb.call1(py, (format!("loading [{}]:", filename),)); }
    if let Some(cb) = &item_type_callback { let _ = cb.call1(py, ("bytes",)); }

    let file = File::open(msp_file_path)?;
    let mut reader = BufReader::with_capacity(1024 * 1024 * 4, file);
    let mut spectrum_list = Vec::new();
    // Lines of the current spectrum, already separated by "\n" (previously: one String per line, then join)
    let mut body = String::with_capacity(16 * 1024);
    let mut total_consumed: u64 = 0;
    let mut last_update = Instant::now();

    let re = Regex::new(r"(?i)FILENAME: .*\n").unwrap();
    let replacement = format!("FILENAME: {}\nFILEHASH: {}\n", filename, file_hash);

    let mut line = String::with_capacity(1024);
    let mut joiner = BlockJoiner::default();
    loop {
        crate::stop::check()?; // stop requested (stop.rs)
        line.clear();
        let bytes_read = reader.read_line(&mut line)?;
        if bytes_read == 0 { break; }
        total_consumed += bytes_read as u64;

        let trimmed = line.trim();
        if trimmed.is_empty() {
            if !body.is_empty() {
                if let Some(done) = joiner.push(&mut body) {
                    spectrum_list.push(assemble_msp_spectrum(&filename, &replacement, &re, &done));
                }

                if last_update.elapsed() >= Duration::from_millis(50) {
                    let current_size = total_consumed;
                    if let Some(cb) = &progress_callback { let _ = cb.call1(py, (current_size,)); }
                    py.allow_threads(|| std::thread::sleep(Duration::from_millis(1)));
                    last_update = Instant::now();
                }
            }
        } else {
            if !body.is_empty() {
                body.push('\n');
            }
            body.push_str(trimmed);
        }
    }

    if let Some(done) = joiner.push(&mut body) {
        spectrum_list.push(assemble_msp_spectrum(&filename, &replacement, &re, &done));
    }
    if let Some(done) = joiner.finish() {
        spectrum_list.push(assemble_msp_spectrum(&filename, &replacement, &re, &done));
    }

    if let Some(cb) = &progress_callback { let _ = cb.call1(py, (total_size,)); }

    Ok(spectrum_list)
}

#[cfg(test)]
mod tests {
    use super::assemble_msp_spectrum;
    use super::BlockJoiner;
    use regex::Regex;

    /// Splits an MSP text like the reader does (empty lines = end of block), with block grouping.
    fn spectra(text: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut j = BlockJoiner::default();
        let mut body = String::new();
        for line in text.lines() {
            let t = line.trim();
            if t.is_empty() {
                if let Some(d) = j.push(&mut body) { out.push(d); }
            } else {
                if !body.is_empty() { body.push('\n'); }
                body.push_str(t);
            }
        }
        if let Some(d) = j.push(&mut body) { out.push(d); }
        if let Some(d) = j.finish() { out.push(d); }
        out
    }

    #[test]
    fn peaks_separated_by_empty_lines_attached_to_spectrum() {
        // Real case from the MoNA MSP (MoNA_0015754): an empty line between each peak
        let t = "Name: A\nDB#: MoNA_0015754\nNum Peaks: 3\n147.0706 1.409837\n\n148.0828 3.317018\n\n172.0348 1.410634\n\nName: B\nNum Peaks: 1\n100 1\n";
        assert_eq!(spectra(t), vec![
            "Name: A\nDB#: MoNA_0015754\nNum Peaks: 3\n147.0706 1.409837\n148.0828 3.317018\n172.0348 1.410634".to_string(),
            "Name: B\nNum Peaks: 1\n100 1".to_string(),
        ]);
        // Metadata, then peaks after an empty line
        assert_eq!(spectra("Name: C\nNum Peaks: 2\n\n85 999; 86 23;\n87\t5 \"ann\"\n"),
                   vec!["Name: C\nNum Peaks: 2\n85 999; 86 23;\n87\t5 \"ann\"".to_string()]);
    }

    #[test]
    fn file_without_this_defect_unchanged() {
        let t = "Name: A\nNum Peaks: 1\n100 1\n\n\nName: B\nComments: \"x=1\"\nNum Peaks: 2\n100 1\n101 2\n\nName: C\n50 2\n";
        assert_eq!(spectra(t), vec!["Name: A\nNum Peaks: 1\n100 1".to_string(),
            "Name: B\nComments: \"x=1\"\nNum Peaks: 2\n100 1\n101 2".to_string(), "Name: C\n50 2".to_string()]);
        // A block of peaks at the start of the file (nothing before) stays a separate block
        assert_eq!(spectra("100 1\n\nName: A\n100 1\n"), vec!["100 1".to_string(), "Name: A\n100 1".to_string()]);
    }

    /// Exact copy of the old assembly (line buffer + join + regex + trim_end).
    fn old_assembly(filename: &str, file_hash: &str, lines: &[&str]) -> String {
        let re = Regex::new(r"(?i)FILENAME: .*\n").unwrap();
        let replacement = format!("FILENAME: {}\nFILEHASH: {}\n", filename, file_hash);
        let mut buffer = vec![format!("FILENAME: {}", filename)];
        for l in lines {
            buffer.push(l.to_string());
        }
        let spectrum = buffer.join("\n") + "\n";
        let replaced = re.replace(&spectrum, replacement.as_str()).to_string();
        replaced.trim_end().to_string()
    }

    #[test]
    fn assembly_identical_to_old() {
        let re = Regex::new(r"(?i)FILENAME: .*\n").unwrap();
        let names = ["MoNA-export-LC-MS-MS_Spectra.msp", "", "nom avec espaces.msp", "accentué_é.msp",
                    "prix$1.msp", "a$$b.msp", "${0}.msp", "ligne\nnouvelle.msp", "filename: piège.msp"];
        let test_spectra: [&[&str]; 4] = [
            &["Name: Caffeine", "Num Peaks: 2", "138.0662 100", "195.0877 45.2"],
            &["seule ligne"],
            &["FILENAME: autre.msp", "Comments: \"filename: x\"", "1 2"],
            &["Name: $1 et \\n", "Num Peaks: 1", "10,5 20,25"],
        ];
        for name in names {
            let hash = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
            let replacement = format!("FILENAME: {}\nFILEHASH: {}\n", name, hash);
            for spectrum_lines in test_spectra {
                let body = spectrum_lines.join("\n");
                assert_eq!(assemble_msp_spectrum(name, &replacement, &re, &body), old_assembly(name, hash, spectrum_lines),
                           "name {name:?}, lines {spectrum_lines:?}");
            }
        }
    }
}
