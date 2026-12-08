// src/compound_db.rs
//! Internal compound database (PubChem + ClassyFire + NPClassifier), kept in RAM in a compact form.
//!
//! For a Python developer: previously, each compound was a small Python-like dictionary
//! (`HashMap<String, HashMap<String, String>>`): the 13 column names were copied
//! 7 million times, numbers and classes converted to text, with dozens of small
//! allocations per row (≈ 14 GB in total).
//!
//! Here we directly keep the Polars columns read from the parquet files (Arrow format:
//! text is stored in one block, chemical classes are categories stored only once,
//! masses stay f64), and we add an INCHIKEY → row number index.
//!
//! The result of a lookup is EXACTLY the one of the old version:
//! - the value is converted to text when it is read, with the same rule as before
//!   (`value_as_text`, copy of the old code);
//! - if an INCHIKEY appears several times, the last occurrence read wins,
//!   as with the old `HashMap::insert` / `extend`;
//! - a column missing from a file returns `None`, a null value returns `Some("")`.
//!
//! This module does not depend on PyO3, so that it can be tested on its own.

use hashbrown::HashMap;
use polars::prelude::*;
use std::fs;
use std::path::Path;

/// Length of a standard InChIKey (e.g. "PGWQMEOSXZWQQQ-UHFFFAOYSA-N").
const STANDARD_KEY_LEN: usize = 27;

/// Converts a Polars cell to text: same rule as the old `read_parquet_to_dict_of_dicts`, except
/// for categorical columns (ontologies: NPCLASS_*, CLASSYFIRE_*): their Polars display added
/// quotes ("\"Alkaloids\"", "\"NOT FOUND\""), copied as-is into the outputs. We take the text alone.
pub fn value_as_text(val: AnyValue) -> String {
    match val {
        AnyValue::String(s) => s.to_string(),
        AnyValue::StringOwned(s) => s.to_string(),
        AnyValue::Null => "".to_string(),
        _ => match val.get_str() {
            Some(s) => s.to_string(),
            None => val.to_string(),
        },
    }
}

/// The columns of a parquet file, aligned on the global column list (`CompoundDb::columns`).
/// `None` = column missing from this file.
#[derive(Default)]
struct Frame {
    columns: Vec<Option<Series>>,
}

/// Location of a compound in the database (returned by `locate`, used by `value`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowLocation {
    pub frame: usize,
    pub row: usize,
}

#[derive(Default)]
pub struct CompoundDb {
    /// Column names (key column excluded), in the order they were met.
    columns: Vec<String>,
    frames: Vec<Frame>,
    /// Global number of the first row of each file (to find the file of a row).
    frame_starts: Vec<u32>,
    /// Index of standard InChIKeys (27 characters): key stored in place, without allocation.
    index_standard: HashMap<[u8; STANDARD_KEY_LEN], u32>,
    /// Index of the other keys (unusual length), just in case.
    index_other: HashMap<Box<str>, u32>,
    /// Total number of rows loaded (all files together).
    total_rows: usize,
}

impl CompoundDb {
    /// Loads a folder of parquet files (or a single file), like the old `load_internal_databases`.
    /// Unreadable files are silently ignored, as before.
    pub fn load(parquet_path: &Path, key_col: &str) -> CompoundDb {
        let mut db = CompoundDb::default();
        if parquet_path.is_dir() {
            if let Ok(entries) = fs::read_dir(parquet_path) {
                // Same reading order as before (read_dir order): matters when a key is duplicated.
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().and_then(|s| s.to_str()) == Some("parquet") {
                        db.add_file(&path, key_col);
                    }
                }
            }
        } else {
            db.add_file(parquet_path, key_col);
        }
        db.finish();
        db
    }

    fn add_file(&mut self, path: &Path, key_col: &str) {
        let df = match fs::File::open(path) {
            Ok(mut file) => match ParquetReader::new(&mut file).finish() {
                Ok(df) => df,
                Err(_) => return,
            },
            Err(_) => return,
        };
        self.add_dataframe(df, key_col);
    }

    /// Adds the rows of a DataFrame (one parquet file).
    pub fn add_dataframe(&mut self, df: DataFrame, key_col: &str) {
        // Without a key column, the old version inserted no row: do the same.
        let key_series = match df.column(key_col) {
            Ok(s) => s.clone(),
            Err(_) => return,
        };
        let n_rows = df.height();
        let start = match self.total_rows.checked_add(n_rows).and_then(|end| u32::try_from(end).ok()) {
            Some(_) => self.total_rows as u32,
            None => {
                eprintln!("⚠ Internal database too large for the index (more than 4 billion rows): file ignored.");
                return;
            }
        };

        // Columns of the file, arranged according to the global list.
        let mut frame = Frame { columns: vec![None; self.columns.len()] };
        for series in df.get_columns() {
            if series.name() == key_col {
                continue;
            }
            let id = match self.columns.iter().position(|c| c == series.name()) {
                Some(id) => id,
                None => {
                    self.columns.push(series.name().to_string());
                    frame.columns.push(None);
                    self.columns.len() - 1
                }
            };
            frame.columns[id] = Some(series.clone());
        }

        // Index: the last occurrence of a key overwrites the previous ones (like HashMap::insert before).
        let mut insert = |key: &str, local_row: usize| {
            if key.is_empty() {
                return; // the old version ignored rows without a key
            }
            let global = start + local_row as u32;
            if key.len() == STANDARD_KEY_LEN {
                let mut k = [0u8; STANDARD_KEY_LEN];
                k.copy_from_slice(key.as_bytes());
                self.index_standard.insert(k, global);
            } else {
                self.index_other.insert(key.into(), global);
            }
        };
        match key_series.str() {
            // Normal case: text column, fast read. None (null) gives "", like value_as_text.
            Ok(ca) => {
                for (i, key) in ca.into_iter().enumerate() {
                    insert(key.unwrap_or(""), i);
                }
            }
            // Other type: same conversion as for the values.
            Err(_) => {
                for i in 0..n_rows {
                    if let Ok(v) = key_series.get(i) {
                        insert(&value_as_text(v), i);
                    }
                }
            }
        }

        self.frame_starts.push(start);
        self.frames.push(frame);
        self.total_rows += n_rows;
    }

    /// Aligns all files on the final column list and frees the extra memory.
    fn finish(&mut self) {
        let n = self.columns.len();
        for frame in &mut self.frames {
            frame.columns.resize(n, None);
        }
        self.index_standard.shrink_to_fit();
        self.index_other.shrink_to_fit();
    }

    /// Number of distinct compounds in the index.
    pub fn len(&self) -> usize {
        self.index_standard.len() + self.index_other.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Column number to pass to `value` (compute it once, before a loop).
    pub fn column_id(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|c| c == name)
    }

    /// Looks up a compound by its INCHIKEY.
    pub fn locate(&self, key: &str) -> Option<RowLocation> {
        let global = if key.len() == STANDARD_KEY_LEN {
            let mut k = [0u8; STANDARD_KEY_LEN];
            k.copy_from_slice(key.as_bytes());
            *self.index_standard.get(&k)?
        } else {
            *self.index_other.get(key)?
        };
        // File holding this row: the last one whose first row is <= global.
        let frame = self.frame_starts.partition_point(|&s| s <= global) - 1;
        Some(RowLocation { frame, row: (global - self.frame_starts[frame]) as usize })
    }

    /// Exact numeric value (f64) of a decimal number column (EXACTMASS, AVERAGEMASS); None if the
    /// column is missing, is not f64, or if the value is null. Used by the RDKit cache, which must return
    /// exactly the computed number (without going through text).
    pub fn value_f64(&self, loc: RowLocation, column_id: usize) -> Option<f64> {
        let series = self.frames.get(loc.frame)?.columns.get(column_id)?.as_ref()?;
        series.f64().ok()?.get(loc.row)
    }

    /// Value of a column for a compound, as text, like the old `row_dict.get(col)`:
    /// `None` if the column does not exist in the compound's file, `Some("")` if the value is null.
    pub fn value(&self, loc: RowLocation, column_id: usize) -> Option<String> {
        let series = self.frames.get(loc.frame)?.columns.get(column_id)?.as_ref()?;
        series.get(loc.row).ok().map(value_as_text)
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap as StdHashMap;

    /// EXACT copy of the old function from loading_db.rs (before the switch to the compact format),
    /// kept here as a reference: the new format must give the same answers.
    fn old_read(filepath: &str, key_col: &str) -> StdHashMap<String, StdHashMap<String, String>> {
        let mut map = StdHashMap::new();
        if let Ok(mut file) = fs::File::open(filepath) {
            if let Ok(df) = ParquetReader::new(&mut file).finish() {
                let headers: Vec<String> = df.get_column_names().iter().map(|s| s.to_string()).collect();
                let n_rows = df.height();
                let columns = df.get_columns();
                for i in 0..n_rows {
                    let mut row_dict = StdHashMap::new();
                    let mut key_val = String::new();
                    for (col_idx, header) in headers.iter().enumerate() {
                        if let Ok(val) = columns[col_idx].get(i) {
                            let val_clean = match val {
                                AnyValue::String(s) => s.to_string(),
                                AnyValue::StringOwned(s) => s.to_string(),
                                AnyValue::Null => "".to_string(),
                                // Only intended difference from the old version: categories without quotes
                                _ => val.get_str().map(|s| s.to_string()).unwrap_or_else(|| val.to_string()),
                            };
                            if header == key_col {
                                key_val = val_clean.clone();
                            }
                            row_dict.insert(header.clone(), val_clean);
                        }
                    }
                    if !key_val.is_empty() {
                        map.insert(key_val, row_dict);
                    }
                }
            }
        }
        map
    }

    /// Old full loading of a folder (same reading order as CompoundDb::load).
    fn old_load(dir: &Path) -> StdHashMap<String, StdHashMap<String, String>> {
        let mut all = StdHashMap::new();
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) == Some("parquet") {
                all.extend(old_read(&path.to_string_lossy(), "INCHIKEY"));
            }
        }
        all
    }

    /// Checks that the new database answers exactly like the old one, for every key and column.
    pub fn compare(dir: &Path) -> usize {
        let old = old_load(dir);
        let db = CompoundDb::load(dir, "INCHIKEY");
        assert_eq!(db.len(), old.len(), "different number of compounds");
        let mut all_cols: Vec<String> = old.values().flat_map(|r| r.keys().cloned()).collect();
        all_cols.sort();
        all_cols.dedup();
        all_cols.push("COLONNE_INEXISTANTE".to_string());
        let mut checked = 0;
        for (key, row) in &old {
            let loc = db.locate(key).unwrap_or_else(|| panic!("missing key: {key}"));
            for col in &all_cols {
                if col == "INCHIKEY" {
                    continue; // never requested by the pipeline
                }
                let new_val = db.column_id(col).and_then(|id| db.value(loc, id));
                assert_eq!(new_val.as_deref(), row.get(col).map(|s| s.as_str()), "key {key}, column {col}");
                checked += 1;
            }
        }
        assert!(db.locate("CLE-QUI-NEXISTE-PAS-XXXXXXX").is_none());
        checked
    }

    fn write_parquet(dir: &Path, name: &str, mut df: DataFrame) {
        let file = fs::File::create(dir.join(name)).unwrap();
        ParquetWriter::new(file).finish(&mut df).unwrap();
    }

    #[test]
    fn same_result_as_old_version() {
        let dir = std::env::temp_dir().join(format!("fraghub_compound_db_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // File 1: key duplicated in the file, null key, empty key, non-standard key,
        // null and NaN mass, categorical class.
        let classes = Series::new("NPCLASS_PATHWAY", &[Some("Alkaloids"), None, Some("Terpenoids"), Some("Alkaloids"), Some("X"), Some("Y")])
            .cast(&DataType::Categorical(None, Default::default())).unwrap();
        let df1 = DataFrame::new(vec![
            Series::new("INCHIKEY", &[Some("AAAAAAAAAAAAAA-BBBBBBBBBB-N"), Some("CCCCCCCCCCCCCC-DDDDDDDDDD-N"), Some("AAAAAAAAAAAAAA-BBBBBBBBBB-N"), None, Some(""), Some("CLE-COURTE")]),
            Series::new("NAME", &[Some("premier"), Some("autre"), Some("doublon gagnant"), Some("sans cle"), Some("cle vide"), None]),
            Series::new("EXACTMASS", &[Some(190.120509056), None, Some(f64::NAN), Some(1.0), Some(2.0), Some(1e-7)]),
            classes,
        ]).unwrap();
        // File 2: overwrites a key of file 1, NAME column missing, new column.
        let df2 = DataFrame::new(vec![
            Series::new("NPCLASS_PATHWAY", &[Some("Polyketides"), Some("Fatty acids")]),
            Series::new("INCHIKEY", &[Some("CCCCCCCCCCCCCC-DDDDDDDDDD-N"), Some("EEEEEEEEEEEEEE-FFFFFFFFFF-N")]),
            Series::new("SMILES", &[Some("CCO"), None]),
        ]).unwrap();
        write_parquet(&dir, "part_0000.parquet", df1);
        write_parquet(&dir, "part_0001.parquet", df2);
        fs::write(dir.join("notes.txt"), "pas un parquet").unwrap();

        let checked = compare(&dir);
        assert!(checked > 0);

        // A few expected answers, written by hand.
        let db = CompoundDb::load(&dir, "INCHIKEY");
        assert_eq!(db.len(), 4);
        let a = db.locate("AAAAAAAAAAAAAA-BBBBBBBBBB-N").unwrap();
        assert_eq!(db.value(a, db.column_id("NAME").unwrap()).as_deref(), Some("doublon gagnant"));
        let c = db.locate("CCCCCCCCCCCCCC-DDDDDDDDDD-N").unwrap();
        assert_eq!(db.value(c, db.column_id("NAME").unwrap()), None); // column missing from file 2
        assert_eq!(db.value(c, db.column_id("SMILES").unwrap()).as_deref(), Some("CCO"));
        assert!(db.locate("CLE-COURTE").is_some());
        // Categorical class (row of the winning duplicate): text without quotes
        assert_eq!(db.value(a, db.column_id("NPCLASS_PATHWAY").unwrap()).as_deref(), Some("Terpenoids"));

        let _ = fs::remove_dir_all(&dir);
    }

    /// Memory used by the process (Linux only), to measure the gain.
    fn memory_mb() -> String {
        fs::read_to_string("/proc/self/status").ok()
            .and_then(|s| s.lines().find(|l| l.starts_with("VmRSS")).map(|l| l.to_string()))
            .unwrap_or_else(|| "measurement unavailable".to_string())
    }

    /// Same check as `compare`, but file by file, so as never to hold the whole old database
    /// in memory (≈ 14 GB). For each file, in reading order:
    /// - the keys for which this file is the last occurrence must give exactly the same values;
    /// - the others must be overwritten by a file read later (as with the old `extend`).
    fn compare_per_file(dir: &Path) -> (usize, usize) {
        let db = CompoundDb::load(dir, "INCHIKEY");
        println!("New database loaded: {} compounds, {}", db.len(), memory_mb());
        let mut cols = db.columns.clone();
        cols.push("COLONNE_INEXISTANTE".to_string());
        let (mut winners, mut values) = (0usize, 0usize);
        let mut frame = 0usize;
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("parquet") {
                continue;
            }
            // Same rule as CompoundDb::add_file to know whether this file gave a "frame".
            let readable = fs::File::open(&path).ok()
                .and_then(|mut f| ParquetReader::new(&mut f).finish().ok())
                .map(|df| df.column("INCHIKEY").is_ok())
                .unwrap_or(false);
            let old = old_read(&path.to_string_lossy(), "INCHIKEY");
            if !readable {
                assert!(old.is_empty());
                continue;
            }
            for (key, row) in &old {
                let loc = db.locate(key).unwrap_or_else(|| panic!("missing key: {key}"));
                if loc.frame == frame {
                    winners += 1;
                    for col in &cols {
                        let new_val = db.column_id(col).and_then(|id| db.value(loc, id));
                        assert_eq!(new_val.as_deref(), row.get(col).map(|s| s.as_str()), "key {key}, column {col}");
                        values += 1;
                    }
                } else {
                    assert!(loc.frame > frame, "key {key}: an older file won");
                }
            }
            println!("  {:?}: {} rows checked", path.file_name().unwrap(), old.len());
            frame += 1;
        }
        // Each compound of the new database was found exactly once as the "winner".
        assert_eq!(winners, db.len(), "different number of compounds");
        (winners, values)
    }

    /// Comparison on the real data:
    /// FRAGHUB_DB_DIR=.../datas/internal_databases.parquet cargo test --release -- --ignored --nocapture
    #[test]
    #[ignore]
    fn same_result_on_real_data() {
        let dir = std::env::var("FRAGHUB_DB_DIR").expect("set FRAGHUB_DB_DIR");
        let (compounds, values) = compare_per_file(Path::new(&dir));
        println!("{compounds} compounds and {values} values compared: all identical");
    }
}
