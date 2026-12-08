// src/set_projects.rs
use pyo3::prelude::*;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

/// Utility function equivalent to Python's `shutil.rmtree`.
///
/// For a Python developer: empties the folder content recursively.
/// It is much faster than in Python because the low-level OS APIs are called directly.
fn remove_files_rust(dir: &Path) -> std::io::Result<()> {
    if dir.is_dir() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() {
                // Rust handles recursive folder deletion natively!
                fs::remove_dir_all(&path)?;
            } else {
                fs::remove_file(&path)?;
            }
        }
    }
    Ok(())
}

/// Reset of the updates, during a run: the content of the output folder is set aside (not
/// deleted), then deleted at the end of a successful run, or restored if the run stops (output_guard.rs).
pub fn reset_updates_for_run(output_directory: &str) -> PyResult<()> {
    crate::output_guard::set_aside_output_directory(Path::new(output_directory))?;
    Ok(())
}

#[pyfunction]
pub fn reset_updates(output_directory: String) -> PyResult<()> {
    let out_path = Path::new(&output_directory);
    let json_update_path = out_path.join("updates.json");

    // Delete the json file if it exists
    if json_update_path.exists() {
        let _ = fs::remove_file(&json_update_path);
    }

    // Empty the folder
    if out_path.exists() {
        let _ = remove_files_rust(out_path);
    }

    Ok(())
}

#[pyfunction]
pub fn init_project(output_directory: String) -> PyResult<()> {
    let out_path = Path::new(&output_directory);

    // 1. Create the root folder if it does not exist
    if !out_path.exists() {
        fs::create_dir_all(out_path)?;
    }

    // 2. Create updates.json (with an empty object "{}")
    let updates_file_path = out_path.join("updates.json");
    if !updates_file_path.exists() {
        // Recorded: removed if the run stops (output_guard.rs)
        crate::output_guard::prepare(&updates_file_path, false)?;
        if let Ok(mut file) = File::create(&updates_file_path) {
            let _ = file.write_all(b"{}");
        }
    }

    // 4. Create the tree (CSV, JSON, MSP) x (NEG, POS)
    let main_directories = ["CSV", "JSON", "MSP"];
    let sub_directories = ["NEG", "POS"];

    for main_dir in &main_directories {
        for sub_dir in &sub_directories {
            let dir_path = out_path.join(main_dir).join(sub_dir);
            if !dir_path.exists() {
                let _ = fs::create_dir_all(&dir_path);
            }
        }
    }

    // 5. Create the folder for the deleted spectra
    let deleted_spectrums_dir = out_path.join("DELETED_SPECTRUMS");
    if !deleted_spectrums_dir.exists() {
        let _ = fs::create_dir_all(&deleted_spectrums_dir);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("fraghub_projet_{}_{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn project_tree_created() {
        let d = test_dir("init");
        init_project(d.to_string_lossy().to_string()).unwrap();
        assert_eq!(fs::read_to_string(d.join("updates.json")).unwrap(), "{}");
        for main in ["CSV", "JSON", "MSP"] {
            for sub in ["NEG", "POS"] {
                assert!(d.join(main).join(sub).is_dir());
            }
        }
        assert!(d.join("DELETED_SPECTRUMS").is_dir());
        // second call: existing updates.json kept as is
        fs::write(d.join("updates.json"), "{\"SPLASH_LIST\":{\"a\":true}}").unwrap();
        init_project(d.to_string_lossy().to_string()).unwrap();
        assert_eq!(fs::read_to_string(d.join("updates.json")).unwrap(), "{\"SPLASH_LIST\":{\"a\":true}}");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn reset_empties_the_folder() {
        let d = test_dir("reset");
        init_project(d.to_string_lossy().to_string()).unwrap();
        fs::write(d.join("CSV").join("POS").join("POS_LC.csv"), "x").unwrap();
        reset_updates(d.to_string_lossy().to_string()).unwrap();
        assert!(d.is_dir() && fs::read_dir(&d).unwrap().count() == 0);
        let _ = fs::remove_dir_all(&d);
    }
}
