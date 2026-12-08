// src/output_guard.rs
//! Protection of the output folder during a run: if the run stops before the end (stop button, Ctrl+C, error),
//! the output folder is restored exactly as it was before the run. Files already present are never damaged.
//!
//! Before writing to a file, each writer calls `prepare(path, append)`. The first time a file is
//! seen in the run, its state is recorded:
//! - new file: deleted on rollback;
//! - appended (update mode): its size and last bytes are recorded; on rollback it is
//!   truncated to its size and its last bytes restored (the JSON writer rewrites the end of the file to append);
//! - replaced: the old file is set aside (renamed, no copy), then restored on rollback.
//! Resetting the updates (`reset_updates`) likewise sets the folder content aside instead of
//! deleting it. At the end of a successful run, `commit` deletes what was set aside.
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Suffix of a replaced file, set aside during the run
const BACKUP_SUFFIX: &str = ".fraghub_backup";
/// Folder where resetting the updates sets aside the former content of the output folder
pub const PREVIOUS_DIR: &str = ".fraghub_previous_run";
/// Number of last bytes kept for an appended file
const TAIL_LEN: u64 = 4096;

enum Change {
    Created,
    Appended { len: u64, tail: Vec<u8> },
    Replaced { backup: PathBuf },
}

struct Journal {
    entries: Vec<(PathBuf, Change)>,
    /// Content set aside by the reset: (output folder, set-aside folder, moved names)
    previous: Option<(PathBuf, PathBuf, Vec<std::ffi::OsString>)>,
    /// Tests only: thread that opened the journal. Tests run in parallel, each in its own thread;
    /// without this, a test that writes files (writers) recorded them in the journal opened at the same time
    /// by this module's test, which erased them when replaying the rollback. Outside tests, nothing changes.
    #[cfg(test)]
    owner: std::thread::ThreadId,
}

/// Journal open and usable from this thread (outside tests: always, if it is open)
fn usable(journal: Option<&mut Journal>) -> Option<&mut Journal> {
    #[cfg(test)]
    let journal = journal.filter(|j| j.owner == std::thread::current().id());
    journal
}

static JOURNAL: Mutex<Option<Journal>> = Mutex::new(None);

/// Start of a run: empty journal.
pub fn begin() {
    *JOURNAL.lock().unwrap() = Some(Journal {
        entries: Vec::new(),
        previous: None,
        #[cfg(test)]
        owner: std::thread::current().id(),
    });
}

/// To call before opening `path` for writing (`append`: append at the end, otherwise replace).
/// Without an open journal (tests, tools), does nothing.
pub fn prepare(path: &Path, append: bool) -> std::io::Result<()> {
    let mut guard = JOURNAL.lock().unwrap();
    let Some(journal) = usable(guard.as_mut()) else { return Ok(()) };
    if journal.entries.iter().any(|(p, _)| p == path) {
        return Ok(()); // already recorded in this run: its pre-run state is known
    }
    let change = if !path.exists() {
        Change::Created
    } else if append {
        let len = fs::metadata(path)?.len();
        let start = len.saturating_sub(TAIL_LEN);
        let mut f = fs::File::open(path)?;
        f.seek(SeekFrom::Start(start))?;
        let mut tail = Vec::with_capacity((len - start) as usize);
        f.read_to_end(&mut tail)?;
        Change::Appended { len, tail }
    } else {
        let mut name = path.as_os_str().to_owned();
        name.push(BACKUP_SUFFIX);
        let backup = PathBuf::from(name);
        if backup.exists() {
            fs::remove_file(&backup)?; // leftover of a forcibly interrupted run
        }
        fs::rename(path, &backup)?;
        Change::Replaced { backup }
    };
    journal.entries.push((path.to_path_buf(), change));
    Ok(())
}

/// Same thing, called from Python (mzSpecLib writing, scripts/mzspeclib_converter.py).
#[pyo3::pyfunction]
pub fn guard_output_file(path: String, append: bool) -> pyo3::PyResult<()> {
    prepare(Path::new(&path), append)?;
    Ok(())
}

/// Reset of the updates: the content of the output folder is set aside (moved into
/// `PREVIOUS_DIR`) instead of being deleted right away. Deleted at the end of a successful run, restored otherwise.
pub fn set_aside_output_directory(out: &Path) -> std::io::Result<()> {
    let mut guard = JOURNAL.lock().unwrap();
    let previous = out.join(PREVIOUS_DIR);
    if previous.exists() {
        fs::remove_dir_all(&previous)?; // leftover of a forcibly interrupted run
    }
    let mut moved = Vec::new();
    if out.is_dir() {
        let names: Vec<_> = fs::read_dir(out)?.filter_map(|e| e.ok()).map(|e| e.file_name()).collect();
        if !names.is_empty() {
            fs::create_dir_all(&previous)?;
        }
        for name in names {
            fs::rename(out.join(&name), previous.join(&name))?;
            moved.push(name);
        }
    }
    match usable(guard.as_mut()) {
        Some(journal) => journal.previous = Some((out.to_path_buf(), previous, moved)),
        // Without a journal (direct call from Python): former behaviour, deletion
        None => {
            if previous.exists() { fs::remove_dir_all(&previous)?; }
        }
    }
    Ok(())
}

/// Successful end of run: what was set aside is deleted.
pub fn commit() {
    let Some(journal) = JOURNAL.lock().unwrap().take() else { return };
    for (_, change) in journal.entries {
        if let Change::Replaced { backup } = change {
            let _ = fs::remove_file(backup);
        }
    }
    if let Some((_, previous, _)) = journal.previous {
        let _ = fs::remove_dir_all(previous);
    }
}

/// Run stopped or failed: the output folder is restored as it was before the run.
/// Returns the files that could not be restored (normally none).
pub fn rollback() -> Vec<String> {
    let Some(journal) = JOURNAL.lock().unwrap().take() else { return Vec::new() };
    let mut failed = Vec::new();
    for (path, change) in journal.entries.into_iter().rev() {
        let res = match change {
            Change::Created => if path.exists() { fs::remove_file(&path) } else { Ok(()) },
            Change::Appended { len, tail } => restore_tail(&path, len, &tail),
            Change::Replaced { backup } => {
                if path.exists() { let _ = fs::remove_file(&path); }
                fs::rename(&backup, &path)
            }
        };
        if let Err(e) = res {
            failed.push(format!("{} ({e})", path.display()));
        }
    }
    if let Some((out, previous, moved)) = journal.previous {
        // Everything the run created is removed, then the old content restored
        if let Ok(entries) = fs::read_dir(&out) {
            for e in entries.filter_map(|e| e.ok()) {
                if e.file_name() == PREVIOUS_DIR { continue; }
                let p = e.path();
                let _ = if p.is_dir() { fs::remove_dir_all(&p) } else { fs::remove_file(&p) };
            }
        }
        for name in moved {
            if let Err(e) = fs::rename(previous.join(&name), out.join(&name)) {
                failed.push(format!("{} ({e})", out.join(&name).display()));
            }
        }
        let _ = fs::remove_dir_all(&previous);
    }
    failed
}

fn restore_tail(path: &Path, len: u64, tail: &[u8]) -> std::io::Result<()> {
    let mut f = OpenOptions::new().write(true).open(path)?;
    f.set_len(len)?;
    f.seek(SeekFrom::Start(len - tail.len() as u64))?;
    f.write_all(tail)?;
    f.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    // The journal is global; in tests it is only used from the thread that opened it (see `usable`):
    // the other tests that write files at the same time are not affected.
    #[test]
    fn rollback_and_commit() {
        let d = std::env::temp_dir().join(format!("fraghub_guard_{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        let (a, b, c) = (d.join("ajout.json"), d.join("remplace.csv"), d.join("nouveau.msp"));
        fs::write(&a, b"[\n  {\"x\": 1}\n]").unwrap();
        fs::write(&b, b"ancien").unwrap();

        // Run stopped: everything is restored
        begin();
        prepare(&a, true).unwrap();
        // the JSON writer rewrites the end then appends
        let mut f = OpenOptions::new().write(true).open(&a).unwrap();
        f.seek(SeekFrom::End(-2)).unwrap();
        f.write_all(b",\n  {\"x\": 2}\n]").unwrap();
        prepare(&b, false).unwrap();
        fs::write(&b, b"nouveau contenu").unwrap();
        prepare(&c, false).unwrap();
        fs::write(&c, b"cree").unwrap();
        prepare(&a, true).unwrap(); // second time: no effect
        assert!(rollback().is_empty());
        assert_eq!(fs::read(&a).unwrap(), b"[\n  {\"x\": 1}\n]");
        assert_eq!(fs::read(&b).unwrap(), b"ancien");
        assert!(!c.exists());
        assert_eq!(fs::read_dir(&d).unwrap().count(), 2, "no set-aside file must remain");

        // Successful run: the new versions stay, nothing is left aside
        begin();
        prepare(&b, false).unwrap();
        fs::write(&b, b"nouveau").unwrap();
        commit();
        assert_eq!(fs::read(&b).unwrap(), b"nouveau");
        assert_eq!(fs::read_dir(&d).unwrap().count(), 2);

        // Reset of the updates then stop: old content restored, run content removed
        let out = d.join("sortie");
        fs::create_dir_all(out.join("CSV/POS")).unwrap();
        fs::write(out.join("CSV/POS/POS_LC.csv"), b"ancien run").unwrap();
        fs::write(out.join("updates.json"), b"{}").unwrap();
        begin();
        set_aside_output_directory(&out).unwrap();
        assert!(!out.join("updates.json").exists());
        fs::create_dir_all(out.join("JSON")).unwrap();
        prepare(&out.join("JSON/x.json"), false).unwrap();
        fs::write(out.join("JSON/x.json"), b"[]").unwrap();
        assert!(rollback().is_empty());
        assert_eq!(fs::read(out.join("CSV/POS/POS_LC.csv")).unwrap(), b"ancien run");
        assert!(out.join("updates.json").exists() && !out.join("JSON").exists() && !out.join(PREVIOUS_DIR).exists());

        // Reset then successful run: old content deleted
        begin();
        set_aside_output_directory(&out).unwrap();
        fs::write(out.join("updates.json"), b"{\"a\": 1}").unwrap();
        commit();
        assert!(!out.join(PREVIOUS_DIR).exists() && !out.join("CSV").exists());
        let _ = fs::remove_dir_all(&d);
    }
}
