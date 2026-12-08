// src/parsers/mod.rs

/// `parsers` module: parses the raw spectra (read by the `loaders` module) into Rust `Spectrum` structures,
/// one parser per format. `dispatcher` sends each input file to the right parser; `raw_metadata`
/// renames raw fields to FragHub keys (rules shared by all formats).
pub mod csv_parser;
pub mod json_parser;
pub mod mgf_parser;
pub mod msp_parser;
pub mod dispatcher;
pub mod raw_metadata;