// src/stop.rs
//! Stop requested by the user (stop button of the interface, Ctrl+C in the terminal).
//!
//! A single flag, shared by all threads (`AtomicBool`: safe reads and writes from any
//! thread, lock-free, at negligible cost). Every long loop watches it (at each batch
//! of spectra, each chunk of file read, each RDKit molecule...): the run stops in less than a second,
//! whatever the step. Before, the stop was only seen between two steps or at a progress bar call.
//! What has already been written to the output folder is restored as before the run (see output_guard.rs).
use pyo3::exceptions::PyException;
use pyo3::prelude::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Stop message, expected verbatim by FragHub.py
pub const STOP_MESSAGE: &str = "Process stopped by user.";

static STOP: AtomicBool = AtomicBool::new(false);
static CTRL_C_PRESSES: AtomicUsize = AtomicUsize::new(0);

/// Tests only: thread of the test that reset the flag (`reset_stop`). Tests run in parallel;
/// without this, a test requesting the stop made the other tests that read a file or write an output
/// fail at the same moment. A requested stop is only seen by that test (and by the threads it waits for itself).
/// Outside tests, nothing changes.
#[cfg(test)]
static OWNER: std::sync::Mutex<Option<std::thread::ThreadId>> = std::sync::Mutex::new(None);

/// Tests only: to be taken by every test that requests the stop, so they do not reset each other.
#[cfg(test)]
pub(crate) static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// True if the stop was requested.
#[inline]
pub fn requested() -> bool {
    let stop = STOP.load(Ordering::Relaxed);
    #[cfg(test)]
    let stop = stop && *OWNER.lock().unwrap() == Some(std::thread::current().id());
    stop
}

/// Requests the stop (callable from any thread).
pub fn request() {
    STOP.store(true, Ordering::Relaxed);
}

/// Python stop error (same message as before).
pub fn error() -> PyErr {
    PyException::new_err(STOP_MESSAGE)
}

/// `Err(stop)` if the stop was requested.
#[inline]
pub fn check() -> PyResult<()> {
    if requested() { Err(error()) } else { Ok(()) }
}

/// Same thing for code that returns errors as text (writers).
#[inline]
pub fn check_str() -> Result<(), String> {
    if requested() { Err(STOP_MESSAGE.to_string()) } else { Ok(()) }
}

/// Writer error converted into a Python error: a stop stays a stop (and not a write error).
pub fn io_error(e: String) -> PyErr {
    if e == STOP_MESSAGE { error() } else { pyo3::exceptions::PyIOError::new_err(e) }
}

/// Stop button of the interface: requests the stop of the current run.
#[pyfunction]
pub fn request_stop() {
    request();
}

/// Resets the flag (at the start of each run).
#[pyfunction]
pub fn reset_stop() {
    STOP.store(false, Ordering::Relaxed);
    CTRL_C_PRESSES.store(0, Ordering::Relaxed);
    #[cfg(test)]
    {
        *OWNER.lock().unwrap() = Some(std::thread::current().id());
    }
}

/// Ctrl+C in the terminal (CLI mode): the first one requests a clean stop (output folder restored as before the
/// run), the second one stops the program right away. Only call in CLI: in the application, Ctrl+C must
/// keep stopping the server.
#[pyfunction]
pub fn install_ctrl_c_handler() {
    // Only once per process (a second installation returns an error, without effect)
    let _ = ctrlc::set_handler(|| {
        if CTRL_C_PRESSES.fetch_add(1, Ordering::Relaxed) == 0 {
            request();
            eprintln!("\n[FragHub] Stop requested: finishing the current task and restoring the output folder as it was before \
                       the run... (Ctrl+C once more to quit right away)");
        } else {
            std::process::exit(130);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flag_shared_between_threads() {
        let _alone = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_stop();
        assert!(check().is_ok());
        std::thread::spawn(request).join().unwrap();
        assert!(requested());
        assert_eq!(check_str().unwrap_err(), STOP_MESSAGE);
        reset_stop();
        assert!(!requested());
    }
}
