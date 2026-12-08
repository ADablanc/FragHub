# build_dataset

Builds a **small test dataset** from a FragHub input folder, to run
the pipeline in a few minutes instead of several hours.

For each `.msp`, `.mgf`, `.json` and `.csv` file of the folder, the tool keeps a random
sample of spectra (uniform draw over the whole file) and writes it into a file with the **same
name and same format** in the output folder.

- The spectra are copied **byte for byte**, without rewriting.
- The splitting follows the same rules as the FragHub readers
  (`scripts/fraghub_rust/src/convertors/loaders.rs`):
  - MSP: blocks of lines separated by an empty line;
  - MGF: up to `END IONS`;
  - JSON: top-level `{...}` objects (GNPS array or JSONL);
  - CSV: header + one record per spectrum.
- The kept spectra stay in their original order.
- The draw is reproducible: same `--seed`, same sample.
- The input folder is never modified. The tool refuses to write inside it.

## Usage

From the project root:

```powershell
cargo run --release --manifest-path scripts/build_dataset/Cargo.toml -- "C:\path\input" [output_dir] [--percent 20 | --per-file 2000] [--seed 42]
```

By default, the output is `<input_dir>-sample`, next to the input folder, with 2000 spectra
per file. A `_sample_info.txt` file (ignored by FragHub) summarizes what was kept.

The tool has no dependencies: it compiles in a few seconds.
