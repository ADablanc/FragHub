use std::collections::HashMap;

/// Standardizes the MS level (MS1, MS2, MS3, etc.).
///
/// Only the digit is kept: "MS2", "ms2" and "2" all give "2", "MS2/MS3" gives "2-3".
///
/// For a Python developer: `.captures_iter()` on a Rust regex returns an iterator of captures.
/// Group 1 (the digit) of each is taken, then `.collect()` gathers everything into a vector
/// (`Vec<&str>`). It is the equivalent of `[m.group(1) for m in pattern.finditer(text)]`.
///
/// # Arguments
/// * `metadata_dict` (HashMap<String, String>): The spectrum metadata dictionary.
///
/// # Returns
/// * `HashMap<String, String>`: The dictionary with the standardized MS level.
pub fn normalize_ms_level(mut metadata_dict: HashMap<String, String>) -> HashMap<String, String> {
    let ms_level = metadata_dict.get("MSLEVEL").cloned().unwrap_or_default();

    if !ms_level.is_empty() {
        // Extract all mentioned MS levels (e.g. "MS2/MS3" -> ["2", "3"]).
        // Keep group 1 (the digit) rather than the whole match, otherwise "MS2" stayed "MS2"
        // while "2" stayed "2": both spellings were mixed in the outputs.
        let matched_levels: Vec<&str> = crate::globals_vars::MS_LEVEL_PATTERN
            .captures_iter(&ms_level)
            .filter_map(|c| c.get(1).map(|m| m.as_str()))
            .collect();

        // If exactly 1 level was found, use it.
        if matched_levels.len() == 1 {
            metadata_dict.insert("MSLEVEL".to_string(), matched_levels[0].to_string());
        } 
        // If several were found, use a combined format (e.g. "2-3")
        else if matched_levels.len() >= 2 {
            // Twice the same level ("MS2-MS2"): a single digit
            let level = if matched_levels[0] == matched_levels[1] {
                matched_levels[0].to_string()
            } else {
                // `format!` is the equivalent of f"{matched_levels[0]}-{matched_levels[1]}"
                format!("{}-{}", matched_levels[0], matched_levels[1])
            };
            metadata_dict.insert("MSLEVEL".to_string(), level);
        } 
        // By default, if nothing matches (or unknown MS), assume MS2.
        else {
            metadata_dict.insert("MSLEVEL".to_string(), "2".to_string());
        }
    } else {
        // By default, assume MS2 if the field is empty.
        metadata_dict.insert("MSLEVEL".to_string(), "2".to_string());
    }

    metadata_dict
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(raw: &str) -> String {
        let mut m = HashMap::new();
        m.insert("MSLEVEL".to_string(), raw.to_string());
        normalize_ms_level(m)["MSLEVEL"].clone()
    }

    #[test]
    fn ms_level_reduced_to_the_digit() {
        assert_eq!(level("MS2"), "2");
        assert_eq!(level("ms2"), "2");
        assert_eq!(level("2"), "2");
        assert_eq!(level("MS1"), "1");
        assert_eq!(level("MS3"), "3");
        assert_eq!(level("MS2/MS3"), "2-3");
        assert_eq!(level("MS2-MS2"), "2");
    }

    #[test]
    fn missing_or_unreadable_ms_level_is_2() {
        assert_eq!(level(""), "2");
        assert_eq!(level("MSn"), "2");
        assert_eq!(normalize_ms_level(HashMap::new())["MSLEVEL"], "2");
    }
}
