use pyo3::prelude::*;
use rayon::prelude::*;
use crate::spectrum::Spectrum;

/// Replaces all empty metadata values with "NOT FOUND".
///
/// For a Python developer: Note `iter_mut()` and `values_mut()`.
/// In Rust, permission to modify (mut) values must be requested explicitly.
/// `*val = ...` dereferences the pointer to the value to write "NOT FOUND"
/// directly into memory, without creating a new dictionary or wasting time.
pub fn normalize_to_not_found_processing(
    _py: Python,
    mut spectrum_list: Vec<Spectrum>,
) -> PyResult<Vec<Spectrum>> {
    _py.allow_threads(|| {
        spectrum_list.par_iter_mut().for_each(|spec| {
            for val in spec.metadata.values_mut() {
                if val.is_empty() {
                    *val = "NOT FOUND".to_string();
                }
            }
        });
    });
    Ok(spectrum_list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loaders::test_support::with_py;

    #[test]
    fn empty_values_written_not_found() {
        let mut s = Spectrum::default();
        s.metadata.insert("NAME".into(), "Caffeine".into());
        s.metadata.insert("RT".into(), "".into());
        let out = with_py(|py| normalize_to_not_found_processing(py, vec![s])).unwrap();
        assert_eq!(out[0].metadata["NAME"], "Caffeine");
        assert_eq!(out[0].metadata["RT"], "NOT FOUND");
    }
}
