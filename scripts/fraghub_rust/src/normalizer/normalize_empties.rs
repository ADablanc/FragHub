// src/normalizer/normalize_empties.rs
use std::collections::HashMap;

/// Standardizes the empty or "null" values of the dictionary into empty strings ("").
/// 
/// For a Python developer: In Rust, a `HashMap<String, String>` (the equivalent of `Dict[str, str]`) 
/// does not allow a value to be `None`. Everything is a `String`.
/// So we iterate over the values and replace them with `""` (empty String).
///
/// # Arguments
/// * `metadata_dict` (HashMap<String, String>): Dictionary containing the metadata.
///
/// # Returns
/// * `HashMap<String, String>`: The dictionary cleaned of null/empty values.
pub fn normalize_empties(mut metadata_dict: HashMap<String, String>) -> HashMap<String, String> {

    // `.values_mut()` creates an iterator that allows modifying (mutating) directly 
    // the dictionary values without touching the keys. It is cleaner than `for (k, v) in dict.items()` in Python.
    for v in metadata_dict.values_mut() {
        if crate::globals_vars::EMPTY_PATTERN.is_match(v) {
            // The star `*` dereferences the mutable reference `&mut String` to replace its content.
            // `String::new()` creates an empty, dynamically allocated string without a garbage collector.
            *v = String::new(); 
        }
        // NB: No need to check f64::NAN here!
        // In Rust, everything is already a String and the `EMPTY_PATTERN` regex already catches "nan".
    }

    metadata_dict // Returns ownership of the modified dictionary.
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn written_empty_values_replaced_by_nothing() {
        let mut m = HashMap::new();
        for (k, v) in [("a", "nan"), ("b", "N/A"), ("c", "unknown"), ("d", "0"), ("e", "$:00in-source"), ("f", "NA"),
                       ("g", "?"), ("h", "None"), ("i", "")] {
            m.insert(k.to_string(), v.to_string());
        }
        let out = normalize_empties(m);
        assert!(out.values().all(|v| v.is_empty()), "{out:?}");
    }

    #[test]
    fn real_values_kept() {
        let mut m = HashMap::new();
        for (k, v) in [("a", "NaCl"), ("b", "10"), ("c", "Unknown compound 3"), ("d", "x2")] {
            m.insert(k.to_string(), v.to_string());
        }
        let out = normalize_empties(m.clone());
        assert_eq!(out["a"], "NaCl");
        assert_eq!(out["b"], "10");
        assert_eq!(out["d"], "x2");
        // "unknown" followed by a space and something else is also read as empty (EMPTY_PATTERN rule)
        assert_eq!(out["c"], "");
    }
}
