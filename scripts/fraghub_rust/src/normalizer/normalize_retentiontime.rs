use std::collections::HashMap;

/// Converts the retention time to minutes (float) whatever the original unit.
///
/// For a Python developer: Note the `match` keyword. It is the very powerful cousin
/// of `switch`/`case` or of the recent `match` in Python 3.10. The Rust compiler will ALWAYS force us
/// to handle every possible case (exhaustiveness), hence the `_ =>` (the default "else" case).
///
/// # Arguments
/// * `metadata_dict` (HashMap<String, String>): The spectrum metadata dictionary.
///
/// # Returns
/// * `HashMap<String, String>`: The dictionary with RT normalized to minutes.
pub fn normalize_retention_time(mut metadata_dict: HashMap<String, String>) -> HashMap<String, String> {
    let rt = metadata_dict.get("RT").cloned().unwrap_or_default();

    if let Some(caps) = crate::globals_vars::RETENTION_TIME_PATTERN.captures(&rt) {
        if let Some(time_match) = caps.get(1) {
            // `.parse::<f64>()` replaces Python's `float(value)`. 
            // If the conversion succeeds (`Ok`), we enter the block.
            if let Ok(time_val) = time_match.as_str().replace(',', ".").parse::<f64>() { // decimal comma accepted
                // Get the unit (regex group 2) or "" by default
                let unit = caps.get(2).map(|m| m.as_str().to_lowercase()).unwrap_or_default();
                
                // The `match` (pattern matching) for the unit conversion
                // Converted value: rounded to 8 decimals ("1.18316667" rather than "1.1831666666666667").
                // Value already in minutes: written as it is in the file.
                let final_rt = match unit.as_str() {
                    "m" | "min" | "minute" | "minutes" | "" => time_val, // Already in minutes
                    "s" | "sec" | "second" | "seconds" => crate::spectrum::round_computed(time_val / 60.0), // Seconds -> Minutes
                    "ms" | "millisecond" | "milliseconds" => crate::spectrum::round_computed(time_val / 60000.0), // Milliseconds -> Minutes
                    _ => time_val, // For safety (the compiler requires it)
                };
                
                metadata_dict.insert("RT".to_string(), final_rt.to_string());
            }
        }
    }
    metadata_dict
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rt(v: &str) -> String {
        let mut m = HashMap::new();
        m.insert("RT".to_string(), v.to_string());
        normalize_retention_time(m)["RT"].clone()
    }

    #[test]
    fn units_converted_to_minutes() {
        assert_eq!(rt("70.99 s"), "1.18316667"); // RTINSECONDS marked at reading; was 1.1831666666666667
        assert_eq!(rt("90 sec"), "1.5");
        assert_eq!(rt("12 ms"), (12.0_f64 / 60000.0).to_string()); // was read as 12 minutes
        assert_eq!(rt("120000 milliseconds"), "2");
        assert_eq!(rt("5.2 min"), "5.2");
        assert_eq!(rt("5 minutes"), "5");
        assert_eq!(rt("3 m"), "3");
        assert_eq!(rt("12,5 s"), "0.20833333"); // decimal comma
        // Already in minutes: all the digits of the file are kept
        assert_eq!(rt("2.0304136276245117 min"), "2.0304136276245117");
        assert_eq!(rt("5,2 min"), "5.2");
    }

    #[test]
    fn bare_number_stays_in_minutes() {
        assert_eq!(rt("5.2"), "5.2");
        assert_eq!(rt("61.971333"), "61.971333");
        assert_eq!(rt(""), "");
    }
}
