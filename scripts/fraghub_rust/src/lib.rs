// src/lib.rs
use pyo3::prelude::*;

/// Main module ("Crate Root") of the Rust extension for Python (PyO3).
///
/// For a Python developer: this is the equivalent of the `__init__.py` file. 
/// It declares all the sub-files (`pub mod ...`) so that the Rust compiler includes them.
/// At the bottom, the `#[pymodule]` macro creates the entry point that Python calls
/// when you run `import fraghub_rust`.

// Memory allocator: mimalloc instead of the system one.
// It changes no result, only the speed of allocations (very numerous
// and parallel during parsing). Only memory reserved by Rust is affected,
// Python keeps its own allocator.
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

// Module declarations
pub mod spectrum;
pub mod globals_vars;
pub mod global_state;
pub mod compound_db;
pub mod loading_db;
pub mod loaders;
pub mod parsers;
pub mod splash_generator;
pub mod duplicatas_remover;
pub mod update_checker;
pub mod normalizer;
pub mod peaks_filters;
pub mod spectrum_cleaning;
pub mod complete_from_pubchem_datas;
pub mod ontologies_completion;
pub mod de_novo_calculation;
pub mod normalize_to_not_found;
pub mod splitter;
pub mod spectra_to_msp;
pub mod writers;
pub mod report;
pub mod set_projects;
pub mod deletion_report;
pub mod rdkit_bridge;
pub mod rdkit_native;
pub mod main_orchestrator;
pub mod mz_correction;
pub mod adduct_mass_calculator;
pub mod database_renormalization;
pub mod stop;
pub mod output_guard;

#[pymodule]
fn fraghub_rust(_py: Python, m: &Bound<'_, PyModule>) -> PyResult<()> {
    // --- Orchestrator ---
    m.add_function(wrap_pyfunction!(main_orchestrator::main_orchestrator, m)?)?;
    // Check: exact mass computed by RDKit C++ (to compare with RDKit Python)
    m.add_function(wrap_pyfunction!(rdkit_native::native_exact_mass, m)?)?;

    // --- Part 1: Loading the databases ---
    m.add_function(wrap_pyfunction!(loading_db::load_internal_databases, m)?)?;
    // Maintenance tool: re-normalizes the SMILES of the internal database (see database_renormalization.rs)
    m.add_function(wrap_pyfunction!(database_renormalization::renormalize_internal_database, m)?)?;

    // --- Projects and reports ---
    m.add_function(wrap_pyfunction!(set_projects::reset_updates, m)?)?;
    m.add_function(wrap_pyfunction!(set_projects::init_project, m)?)?;

    // --- Stop (stop button, Ctrl+C) and output folder protection ---
    m.add_function(wrap_pyfunction!(stop::request_stop, m)?)?;
    m.add_function(wrap_pyfunction!(stop::reset_stop, m)?)?;
    m.add_function(wrap_pyfunction!(stop::install_ctrl_c_handler, m)?)?;
    m.add_function(wrap_pyfunction!(output_guard::guard_output_file, m)?)?;


    Ok(())
}
