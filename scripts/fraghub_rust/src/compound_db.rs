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

/// .parquet files of a folder, sorted by name (part_0000, part_0001…).
/// The order matters when a key is duplicated: the file read last wins. `read_dir` guarantees no order:
/// alphabetical on Windows (NTFS) but arbitrary on Linux (ext4); sorting keeps the Windows behavior everywhere.
pub fn parquet_files_sorted(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut files: Vec<std::path::PathBuf> = match fs::read_dir(dir) {
        Ok(entries) => entries.flatten().map(|e| e.path())
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("parquet"))
            .collect(),
        Err(_) => Vec::new(),
    };
    files.sort();
    files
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
            for path in parquet_files_sorted(parquet_path) {
                db.add_file(&path, key_col);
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

    fn write_parquet(dir: &Path, name: &str, mut df: DataFrame) {
        let file = fs::File::create(dir.join(name)).unwrap();
        ParquetWriter::new(file).finish(&mut df).unwrap();
    }

    /// Expected answers written by hand. The files are read in name order whatever the file system
    /// (read_dir order is arbitrary on Linux): a key present in part_0000 and part_0001 takes the values of part_0001.
    #[test]
    fn load_gives_expected_values() {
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
        // Written in reverse order: the reading order must not depend on the creation order.
        write_parquet(&dir, "part_0001.parquet", df2);
        write_parquet(&dir, "part_0000.parquet", df1);
        fs::write(dir.join("notes.txt"), "pas un parquet").unwrap();

        let db = CompoundDb::load(&dir, "INCHIKEY");
        assert_eq!(db.len(), 4);
        let a = db.locate("AAAAAAAAAAAAAA-BBBBBBBBBB-N").unwrap();
        assert_eq!(db.value(a, db.column_id("NAME").unwrap()).as_deref(), Some("doublon gagnant"));
        let c = db.locate("CCCCCCCCCCCCCC-DDDDDDDDDD-N").unwrap();
        assert_eq!(db.value(c, db.column_id("NAME").unwrap()), None); // column missing from file 2
        assert_eq!(db.value(c, db.column_id("SMILES").unwrap()).as_deref(), Some("CCO"));
        assert_eq!(db.value(c, db.column_id("NPCLASS_PATHWAY").unwrap()).as_deref(), Some("Polyketides"));
        assert!(db.locate("CLE-COURTE").is_some());
        assert!(db.locate("CLE-QUI-NEXISTE-PAS-XXXXXXX").is_none());
        // Categorical class (row of the winning duplicate): text without quotes
        assert_eq!(db.value(a, db.column_id("NPCLASS_PATHWAY").unwrap()).as_deref(), Some("Terpenoids"));
        // Column that does not exist
        assert!(db.column_id("COLONNE_INEXISTANTE").is_none());

        let _ = fs::remove_dir_all(&dir);
    }
}
