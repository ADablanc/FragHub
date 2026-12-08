//! build_dataset: builds a smaller test dataset from a FragHub input folder.
//!
//! For each .msp, .mgf, .json and .csv file of the folder, part of the spectra is kept,
//! drawn at random over the whole file (hence representative), and written to a file with the
//! same name and the same format in the output folder.
//!
//! Two sampling modes:
//! - `--percent P` (default: 20): each spectrum is kept with a probability of P %.
//!   Selection happens while reading: nothing is kept in memory, even for 20 % of 11 GB.
//!   The number kept is close to P % of the total (independent draw for each spectrum).
//! - `--per-file N`: exactly N spectra per file (or all of them if there are fewer),
//!   uniform "reservoir" sampling. The N spectra are kept in memory before writing.
//!
//! Spectra are copied BYTE FOR BYTE (no rewriting), in their original order, and
//! split with the same rules as the FragHub readers (scripts/fraghub_rust/src/convertors/loaders.rs):
//! - MSP : one spectrum = a block of non-empty lines, separated by an empty line;
//! - MGF : one spectrum = all lines up to "END IONS" included;
//! - JSON: one spectrum = a top-level {...} object (GNPS array format or JSONL);
//! - CSV : the header line + one record per spectrum (quoted fields
//!          spanning several lines are handled).
//! Sampling is reproducible: same seed (--seed) = same sample.
//!
//! Usage:
//!   cargo run --release -- <input_folder> [output_folder] [--percent P | --per-file N] [--seed S]
//! Default: 20 % of the spectra of each file, seed 42, output = "<input_folder>-sample".

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

// ---------------------------------------------------------------------------
// Reproducible random sampling (no external dependency)
// ---------------------------------------------------------------------------

/// Small pseudo-random generator (SplitMix64): fast, reproducible, good enough for sampling.
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform integer in 0..=max.
    fn below_or_equal(&mut self, max: u64) -> u64 {
        // Rejection to avoid the modulo bias
        let n = max.wrapping_add(1);
        if n == 0 {
            return self.next_u64();
        }
        let zone = u64::MAX - (u64::MAX % n);
        loop {
            let x = self.next_u64();
            if x < zone {
                return x % n;
            }
        }
    }

    /// Uniform real number in [0, 1).
    fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
}

// ---------------------------------------------------------------------------
// Writing the output file, according to the format
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Format {
    Msp,
    Mgf,
    Json,
    Csv,
}

/// Writes the selected spectra to the output file, with the format's separators.
struct OutWriter {
    w: BufWriter<File>,
    format: Format,
    /// Line ending of the original file (CRLF or LF), to write the separators in the same style
    nl: &'static [u8],
    written: usize,
    /// CSV header (written before the first record)
    header: Vec<u8>,
    started: bool,
}

impl OutWriter {
    fn create(path: &Path, format: Format) -> io::Result<Self> {
        Ok(OutWriter {
            w: BufWriter::with_capacity(8 * 1024 * 1024, File::create(path)?),
            format,
            nl: b"\n",
            written: 0,
            header: Vec::new(),
            started: false,
        })
    }

    fn start(&mut self) -> io::Result<()> {
        if self.started {
            return Ok(());
        }
        self.started = true;
        match self.format {
            Format::Json => self.w.write_all(b"[\n")?,
            Format::Csv => {
                self.w.write_all(&self.header)?;
                if !self.header.is_empty() && !self.header.ends_with(b"\n") {
                    self.w.write_all(self.nl)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn block(&mut self, b: &[u8]) -> io::Result<()> {
        self.start()?;
        match self.format {
            Format::Msp => {
                self.w.write_all(b)?;
                if !b.ends_with(b"\n") {
                    self.w.write_all(self.nl)?; // last line of the file without a line break
                }
                self.w.write_all(self.nl)?; // empty separator line
            }
            Format::Mgf | Format::Csv => {
                self.w.write_all(b)?;
                if !b.ends_with(b"\n") {
                    self.w.write_all(self.nl)?;
                }
            }
            Format::Json => {
                if self.written > 0 {
                    self.w.write_all(b",\n")?;
                }
                self.w.write_all(b)?;
            }
        }
        self.written += 1;
        Ok(())
    }

    fn finish(mut self) -> io::Result<()> {
        self.start()?;
        if self.format == Format::Json {
            self.w.write_all(b"\n]\n")?;
        }
        self.w.flush()
    }
}

// ---------------------------------------------------------------------------
// Spectrum selection
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum Mode {
    /// Percentage of spectra (0 < p <= 100), independent draw for each one
    Percent(f64),
    /// Fixed number of spectra per file (reservoir sampling)
    Count(usize),
}

/// Decides which spectra to keep. The format readers call it like this, for each spectrum:
/// `begin()` (at the start), `push()` (its bytes), then `commit()` (complete spectrum) or `abort()`
/// (not a real spectrum, e.g. an incomplete end of file).
/// The decision is made in `begin()`: a spectrum that is not selected is never copied in memory.
struct Selector {
    mode: Mode,
    rng: Rng,
    seen: u64,
    kept: usize,
    /// Percentage mode: bytes of the current spectrum, if it is selected
    current: Option<Vec<u8>>,
    /// Fixed-number mode: (spectrum number, bytes) of the selected spectra
    slots: Vec<(u64, Vec<u8>)>,
    current_slot: Option<usize>,
    /// Spectrum replaced by the current spectrum, set aside as long as the latter is not complete
    evicted: Option<(u64, Vec<u8>)>,
}

impl Selector {
    fn new(mode: Mode, seed: u64) -> Self {
        Selector { mode, rng: Rng(seed), seen: 0, kept: 0, current: None, slots: Vec::new(), current_slot: None, evicted: None }
    }

    /// Start of a new spectrum.
    fn begin(&mut self) {
        let i = self.seen;
        self.seen += 1;
        match self.mode {
            Mode::Percent(p) => {
                self.current = if self.rng.unit() * 100.0 < p { Some(Vec::new()) } else { None };
            }
            Mode::Count(k) => {
                self.current_slot = if (i as usize) < k {
                    self.slots.push((i, Vec::new()));
                    Some(self.slots.len() - 1)
                } else {
                    let j = self.rng.below_or_equal(i) as usize;
                    if j < k {
                        self.evicted = Some(std::mem::replace(&mut self.slots[j], (i, Vec::new())));
                        Some(j)
                    } else {
                        None
                    }
                };
            }
        }
    }

    fn push(&mut self, bytes: &[u8]) {
        if let Some(buf) = self.current.as_mut() {
            buf.extend_from_slice(bytes);
        } else if let Some(slot) = self.current_slot {
            self.slots[slot].1.extend_from_slice(bytes);
        }
    }

    /// The current spectrum is complete: it is validated (and written right away in percentage mode).
    fn commit(&mut self, out: &mut OutWriter) -> io::Result<()> {
        if let Some(buf) = self.current.take() {
            out.block(&buf)?;
            self.kept += 1;
        }
        self.current_slot = None;
        self.evicted = None;
        Ok(())
    }

    /// The current spectrum was not a real spectrum: cancel as if it had never existed.
    fn abort(&mut self) {
        self.current = None;
        if let Some(slot) = self.current_slot.take() {
            match self.evicted.take() {
                Some(old) => self.slots[slot] = old, // put back the replaced spectrum
                None => {
                    self.slots.pop(); // it had just been added at the end
                }
            }
        }
        self.seen -= 1;
    }

    /// End of file: in fixed-number mode, writes the selected spectra in their original order.
    fn finish(mut self, mut out: OutWriter) -> io::Result<Sample> {
        if let Mode::Count(_) = self.mode {
            self.slots.sort_by_key(|(i, _)| *i);
            for (_, b) in &self.slots {
                out.block(b)?;
            }
            self.kept = self.slots.len();
        }
        out.finish()?;
        Ok(Sample { total: self.seen, kept: self.kept })
    }
}

/// Result of sampling one file.
struct Sample {
    total: u64,
    kept: usize,
}

// ---------------------------------------------------------------------------
// Reading helpers
// ---------------------------------------------------------------------------

/// Same test as the FragHub readers: `line.trim()` (Unicode whitespace included).
fn trimmed(line: &[u8]) -> std::borrow::Cow<'_, str> {
    match std::str::from_utf8(line) {
        Ok(s) => std::borrow::Cow::Borrowed(s.trim()),
        Err(_) => std::borrow::Cow::Owned(String::from_utf8_lossy(line).trim().to_string()),
    }
}

/// Line ending used by a line (CRLF or LF).
fn newline_of(line: &[u8]) -> &'static [u8] {
    if line.ends_with(b"\r\n") { b"\r\n" } else { b"\n" }
}

fn open_reader(path: &Path) -> io::Result<BufReader<File>> {
    Ok(BufReader::with_capacity(8 * 1024 * 1024, File::open(path)?))
}

// ---------------------------------------------------------------------------
// MSP: blocks of non-empty lines separated by an empty line
// ---------------------------------------------------------------------------
fn sample_msp(input: &Path, output: &Path, mode: Mode, seed: u64) -> io::Result<Sample> {
    let mut reader = open_reader(input)?;
    let mut out = OutWriter::create(output, Format::Msp)?;
    let mut sel = Selector::new(mode, seed);
    let mut nl_known = false;
    let mut in_block = false;
    let mut line = Vec::with_capacity(4096);
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        if !nl_known {
            out.nl = newline_of(&line);
            nl_known = true;
        }
        if trimmed(&line).is_empty() {
            if in_block {
                sel.commit(&mut out)?; // end of the current spectrum
            }
            in_block = false;
        } else {
            if !in_block {
                sel.begin();
                in_block = true;
            }
            sel.push(&line);
        }
    }
    if in_block {
        sel.commit(&mut out)?; // last spectrum, without an empty line after it
    }
    sel.finish(out)
}

// ---------------------------------------------------------------------------
// MGF: all lines up to "END IONS" included
// ---------------------------------------------------------------------------
fn sample_mgf(input: &Path, output: &Path, mode: Mode, seed: u64) -> io::Result<Sample> {
    let mut reader = open_reader(input)?;
    let mut out = OutWriter::create(output, Format::Mgf)?;
    let mut sel = Selector::new(mode, seed);
    let mut nl_known = false;
    let mut started = false;
    let mut line = Vec::with_capacity(4096);
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        if !nl_known {
            out.nl = newline_of(&line);
            nl_known = true;
        }
        if !started {
            sel.begin();
            started = true;
        }
        sel.push(&line);
        if trimmed(&line) == "END IONS" {
            sel.commit(&mut out)?;
            started = false; // the next spectrum starts on the following line
        }
    }
    // Like FragHub: what follows the last "END IONS" is not a spectrum.
    if started {
        sel.abort();
    }
    sel.finish(out)
}

// ---------------------------------------------------------------------------
// JSON: top-level {...} objects (same automaton as load_spectrum_list_json)
// ---------------------------------------------------------------------------
fn sample_json(input: &Path, output: &Path, mode: Mode, seed: u64) -> io::Result<Sample> {
    let mut reader = open_reader(input)?;
    let mut out = OutWriter::create(output, Format::Json)?;
    let mut sel = Selector::new(mode, seed);
    let mut depth: u64 = 0;
    let mut in_string = false;
    let mut escaped = false;
    loop {
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            break;
        }
        let n = buf.len();
        // Start of the current object in this chunk (to copy its bytes in one go)
        let mut start_in_chunk = if depth > 0 { Some(0) } else { None };
        for (pos, &b) in buf.iter().enumerate() {
            if depth == 0 && b == b'{' && !in_string {
                sel.begin();
                start_in_chunk = Some(pos);
            }
            if in_string {
                if escaped {
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == b'"' {
                    in_string = false;
                }
            } else {
                match b {
                    b'"' => in_string = true,
                    b'{' => depth += 1,
                    b'}' => {
                        if depth > 0 {
                            depth -= 1;
                            if depth == 0 {
                                sel.push(&buf[start_in_chunk.unwrap_or(0)..=pos]);
                                sel.commit(&mut out)?;
                                start_in_chunk = None;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        // Object started but not finished in this chunk: keep the part already read
        if depth > 0 {
            sel.push(&buf[start_in_chunk.unwrap_or(0)..n]);
        }
        reader.consume(n);
    }
    // Object not finished at end of file: FragHub ignores it, do the same.
    if depth > 0 {
        sel.abort();
    }
    sel.finish(out)
}

// ---------------------------------------------------------------------------
// CSV: header + records (a quoted field can contain line breaks)
// ---------------------------------------------------------------------------
fn sample_csv(input: &Path, output: &Path, mode: Mode, seed: u64) -> io::Result<Sample> {
    let mut reader = open_reader(input)?;
    let mut out = OutWriter::create(output, Format::Csv)?;
    let mut sel = Selector::new(mode, seed);
    let mut header_done = false;
    let mut record_open = false; // record in progress
    let mut quotes_odd = false; // unclosed quotes
    let mut line = Vec::with_capacity(4096);
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        let odd_in_line = line.iter().filter(|&&c| c == b'"').count() % 2 == 1;
        if !header_done {
            out.header.extend_from_slice(&line);
            quotes_odd ^= odd_in_line;
            if !quotes_odd {
                header_done = true;
                out.nl = newline_of(&line);
            }
            continue;
        }
        if !record_open {
            if trimmed(&line).is_empty() {
                continue; // empty line between two records
            }
            sel.begin();
            record_open = true;
            quotes_odd = false;
        }
        sel.push(&line);
        quotes_odd ^= odd_in_line;
        if !quotes_odd {
            sel.commit(&mut out)?;
            record_open = false;
        }
    }
    // Quoted record never closed: keep it as-is (the CSV reader will decide)
    if record_open {
        sel.commit(&mut out)?;
    }
    sel.finish(out)
}

// ---------------------------------------------------------------------------
// Main program
// ---------------------------------------------------------------------------

struct Args {
    input: PathBuf,
    output: PathBuf,
    mode: Mode,
    seed: u64,
}

const USAGE: &str = "Usage: build_dataset <input_folder> [output_folder] [--percent P | --per-file N] [--seed S]
  --percent P  : percentage of spectra kept in each file, drawn at random (default: 20)
  --per-file N : fixed number of spectra kept per file, drawn at random
  --seed S     : seed of the random draw (default: 42)
  Default output: <input_folder>-sample";

fn parse_args() -> Result<Args, String> {
    let mut positional = Vec::new();
    let mut mode: Option<Mode> = None;
    let mut seed = 42u64;
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "-h" | "--help" => return Err(String::new()),
            "--percent" => {
                if mode.is_some() {
                    return Err("--percent and --per-file cannot be used together".into());
                }
                let p: f64 = it.next().map(|v| v.trim_end_matches('%').replace(',', "."))
                    .and_then(|v| v.parse().ok()).filter(|&v: &f64| v > 0.0 && v <= 100.0)
                    .ok_or("--percent expects a number between 0 (excluded) and 100, for example 20")?;
                mode = Some(Mode::Percent(p));
            }
            "--per-file" => {
                if mode.is_some() {
                    return Err("--percent and --per-file cannot be used together".into());
                }
                let k = it.next().and_then(|v| v.parse().ok()).filter(|&v| v > 0)
                    .ok_or("--per-file expects an integer > 0")?;
                mode = Some(Mode::Count(k));
            }
            "--seed" => {
                seed = it.next().and_then(|v| v.parse().ok()).ok_or("--seed expects an integer")?;
            }
            _ if a.starts_with("--") => return Err(format!("unknown option: {a}")),
            _ => positional.push(PathBuf::from(a)),
        }
    }
    if positional.len() > 2 {
        return Err("too many arguments".into());
    }
    let input = positional.first().cloned().ok_or("missing input folder")?;
    let output = match positional.get(1) {
        Some(p) => p.clone(),
        None => {
            let name = input.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "input".into());
            input.with_file_name(format!("{name}-sample"))
        }
    };
    Ok(Args { input, output, mode: mode.unwrap_or(Mode::Percent(20.0)), seed })
}

fn fmt_size(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1024.0 { format!("{:.2} GB", mb / 1024.0) } else { format!("{:.1} MB", mb) }
}

fn describe(mode: Mode) -> String {
    match mode {
        Mode::Percent(p) => format!("{p} % of the spectra of each file"),
        Mode::Count(k) => format!("{k} spectra per file"),
    }
}

fn run(args: &Args) -> Result<(), String> {
    if !args.input.is_dir() {
        return Err(format!("input folder not found: {}", args.input.display()));
    }
    // Safety: never write into the input folder (the originals would be overwritten)
    let input_abs = fs::canonicalize(&args.input).map_err(|e| e.to_string())?;
    fs::create_dir_all(&args.output).map_err(|e| format!("creating {}: {e}", args.output.display()))?;
    let output_abs = fs::canonicalize(&args.output).map_err(|e| e.to_string())?;
    if output_abs == input_abs || output_abs.starts_with(&input_abs) {
        return Err("the output folder must be outside the input folder".into());
    }

    let mut files: Vec<PathBuf> = fs::read_dir(&args.input).map_err(|e| e.to_string())?
        .flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
    files.sort();

    println!("Input   : {}", args.input.display());
    println!("Output  : {}", args.output.display());
    println!("Sampling: {}, at random, seed {}\n", describe(args.mode), args.seed);

    let mut summary = format!("Sample created by scripts/build_dataset\nSource: {}\nSampling: {}\nSeed: {}\n\n",
                              args.input.display(), describe(args.mode), args.seed);
    let start_all = Instant::now();
    let (mut total_in, mut total_out) = (0u64, 0u64);
    for path in &files {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        // Same rule as FragHub (parsing_to_dict.rs): lowercase extension, case-sensitive
        let sampler: fn(&Path, &Path, Mode, u64) -> io::Result<Sample> =
            if name.ends_with(".msp") { sample_msp }
            else if name.ends_with(".mgf") { sample_mgf }
            else if name.ends_with(".json") { sample_json }
            else if name.ends_with(".csv") { sample_csv }
            else {
                println!("  (skipped, format not read by FragHub) {name}");
                continue;
            };
        let out_path = args.output.join(&name);
        let size_in = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        print!("  {name} ({}) ... ", fmt_size(size_in));
        io::stdout().flush().ok();
        let t = Instant::now();
        match sampler(path, &out_path, args.mode, args.seed) {
            Ok(s) => {
                let size_out = fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0);
                total_in += size_in;
                total_out += size_out;
                let pct = if s.total > 0 { 100.0 * s.kept as f64 / s.total as f64 } else { 0.0 };
                let line = format!("{} / {} spectra ({:.1} %), {} ({:.1} s)",
                                   s.kept, s.total, pct, fmt_size(size_out), t.elapsed().as_secs_f64());
                println!("{line}");
                summary.push_str(&format!("{name}: {line}\n"));
            }
            Err(e) => {
                println!("ERROR: {e}");
                let _ = fs::remove_file(&out_path);
                summary.push_str(&format!("{name}: ERROR {e}\n"));
            }
        }
    }
    // Summary next to the files (.txt extension: ignored by FragHub)
    let _ = fs::write(args.output.join("_sample_info.txt"), &summary);
    println!("\nDone in {:.1} s: {} → {}", start_all.elapsed().as_secs_f64(), fmt_size(total_in), fmt_size(total_out));
    Ok(())
}

fn main() {
    let args = match parse_args() {
        Ok(a) => a,
        Err(msg) => {
            if !msg.is_empty() {
                eprintln!("Error: {msg}\n");
            }
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    };
    if let Err(e) = run(&args) {
        eprintln!("Error: {e}");
        std::process::exit(1);
    }
}
