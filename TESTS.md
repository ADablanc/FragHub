# FragHub tests

This guide explains how to run the FragHub automated tests, read their result and write new ones.

## The principle

A **unit test** is a small function that calls a FragHub function with a chosen input, then
checks the result. For example:

```python
def test_adduct_charge():
    assert adduct_charge("[M+2H]2+") == 2
```

If the result is not the expected one, the test **fails** and says what it got.

- Write one test per important behaviour, and in particular one test for each fixed bug, with the real example
  that revealed it: the bug cannot come back unnoticed.
- All tests run at once, in a few seconds. Run them after each change and before each
  commit: if a fix breaks something else, a test shows it right away. This is the
  **non-regression** safety net.
- A test never touches the real data. It builds its small inputs in a temporary folder, deleted
  afterwards, and does not use the Internet: a small local server replaces Zenodo when needed.

There are three kinds of tests, from the smallest to the widest:

| Kind | What it checks | Duration |
|---|---|---|
| Unit test | one function, with a chosen input | a few milliseconds |
| Complete engine test (`tests/test_pipeline.py`) | a whole run, from reading to writing, on a few hand-written spectra | less than a second per run |
| End-to-end test (`tests/test_end_to_end.py`) | the whole of FragHub on real data, compared with a reference output | less than a minute |

FragHub has three languages, hence three tools:

| Part | Tool | Where the tests are |
|---|---|---|
| Rust engine (`scripts/fraghub_rust`) | `cargo test` | in each `.rs` file, at the end, in the `#[cfg(test)] mod tests` block |
| Python (`scripts/`, build scripts) | `pytest` | `tests/` folder, `test_*.py` files |
| Interface (`GUI/`) | `vitest` | `GUI/tests/` folder, `*.test.js` files |

## What to install (once)

The same tools as for building FragHub from source (see `documentation/Documentation.md`):
- Rust (`cargo`) and RDKit C++ in `~/rdkit_cpp`, or in the folder given by the `RDKIT_PREFIX` variable;
- the project's Python environment: `uv sync` at the root. It also installs `pytest` and what the tests
  use (`dev` group of `pyproject.toml`). `uv sync` may recompile the Rust module, which takes a few
  minutes;
- for the interface: Node.js, then `npm install` in `GUI/`. It also installs Vitest and the test tools
  (`devDependencies` of `package.json`).

## Running the tests

From the root of the repository:

```powershell
python run_tests.py                 # everything
python run_tests.py --rust          # only the Rust engine
python run_tests.py --python        # only the Python tests
python run_tests.py --gui           # only the interface
python run_tests.py --rust adduct   # only the tests whose name contains "adduct"
```

On Windows, use the project's Python: `.\.venv\Scripts\python.exe run_tests.py`.

`run_tests.py` sets up what the tests need by itself, there is nothing to type beforehand:
- **Windows**: the RDKit C++ and Python (`python3xx.dll`) DLLs are put at the front of the PATH. RDKit C++ is placed
  before any other RDKit, for example one from a conda environment, which has DLLs with the same name.
- **macOS / Linux**: linking against `libpython`, which PyO3 does not do for a Python module.

The first time, `cargo test` compiles the whole engine in test mode: several minutes. Afterwards, only the
modified files are recompiled.

Each tool can also be run by hand:
- `cd scripts/fraghub_rust` then `cargo test --lib`, once the PATH is set as above;
- `python -m pytest` from the root, with the `.venv` Python;
- `python -m pytest tests/test_internal_database.py -v` for a single file, listing each test.

## Reading the result

At the end, `run_tests.py` prints one line per part:

```
✔ rust: all tests pass
✘ python: at least one test fails (see above)
```

Further up, each tool gives the details of what failed. For pytest:

```
FAILED tests/test_internal_database.py::test_resume_after_interruption
    assert handler.requests == ["bytes=1500-"]
E   AssertionError: assert [None] == ['bytes=1500-']
```

- The first line gives the file and the name of the test.
- The `assert` line is the check that failed.
- The `E` line gives what was obtained, on the left, and what was expected, on the right.

For cargo:

```
---- normalizer::normalize_name::tests::energy_read_from_the_comment stdout ----
assertion `left == right` failed
  left: "30"
 right: "30 eV"
```

Here, `left` is the value obtained and `right` the expected value.

A failing test means one of two things:
- **either the code changed behaviour unintentionally**: the code must be fixed;
- **or the change is intended**: the test must then be updated, saying so in the commit.

Tests marked `ignored` in the cargo output need the real internal database (1 GB) and do not run
by default. To run them: `cargo test --lib -- --ignored`, with the PATH set.

## The end-to-end test

`tests/test_end_to_end.py` runs **the whole of FragHub** on a small real input set (`tests/data/end_to_end/input`:
a few spectra from each source and each format, plus a random draw from the original files). It
then compares **each output file, byte for byte**, with a recorded reference output
(`tests/data/end_to_end/reference`). This is what guarantees that a change does not alter a result
unnoticed.

- It needs the real internal database, and takes less than a minute (mostly loading the database). Without the
  database, it is skipped. To run the other tests without it: `python run_tests.py --fast`.
- If it fails, it gives the file that differs and the first differing lines (`-`: reference, `+`: actual).
- If the change is **intended** (bug fix, new database version), regenerate the reference,
  look at the differences with git, then commit it together with the change:

```powershell
python -m pytest tests/test_end_to_end.py --update-reference
git diff --stat tests/data/end_to_end/reference
```

## The complete engine tests

`tests/test_pipeline.py` runs the engine (`fraghub_rust.main_orchestrator`, as `FragHub.py` does) on very
small files that the test writes itself. The internal database is a **mini database of two molecules** (caffeine,
quercetin) built by the test: no need for the real database, and a run takes less than a second.

Each test checks a precise result, for example:
- the same spectrum written in MSP, MGF, JSON, JSONL and CSV gives the same peaks and the same fields;
- each deletion reason sends the spectrum to the right `DELETED_SPECTRUMS` file;
- each of the twelve libraries (POS / NEG × LC / GC / DI × experimental / in silico) receives its spectrum; DI spectra are written to the LC files (no DI file);
- a second run on the same folder only adds the new spectra; a stop restores the folder as it was;
- a disabled filter no longer deletes anything.

To add a case, write the spectrum with `msp(...)`, `mgf(...)`, `json_object(...)` or `csv_file(...)`,
call `run_ok(...)`, then look at `result.kept` (written spectra) and `result.deleted` (deleted spectra):

```python
def test_adduct_read_from_name(engine, tmp_path):
    source = write(tmp_path, "a.msp", msp("TEST_1", Name="Caffeine [M+Na]+", Precursor_type=None, PrecursorMZ="217.0696"))
    result = run_ok(engine, tmp_path / "out", [source])
    assert result.kept["TEST_1"]["PRECURSORTYPE"] == "[M+Na]+"
```

- `msp("TEST_1", ...)` starts from a correct caffeine spectrum, with identifier `TEST_1`; each argument replaces
  a line, `None` removes it.
- The identifier must not be a value that FragHub takes for an empty field (`X`, `NA`, `0`…).
- Two test spectra never have the same peaks (otherwise one would be deleted as a duplicate of the other), unless
  you give `peaks=` yourself.

### The compiled engine must be up to date

The Python tests that run the engine (`test_pipeline.py`, `test_end_to_end.py`) use the **compiled** engine
installed in `.venv`, not the Rust sources. After a change to the Rust code, you must therefore recompile:

```powershell
python build_backend.py --rust-only
```

Otherwise these tests would check the old code. To avoid that, they **stop** if a file of
`scripts/fraghub_rust/src` is newer than the installed engine, giving the name of the file. The first line
of pytest gives the build date of the engine. If only Rust tests changed (the FragHub code is the
same), you can override this: `python -m pytest --allow-stale-engine`.

The Rust tests (`cargo test`) always compile the sources: they are not affected.

## The interface tests

`GUI/tests/` contains the tests of the Nuxt / Vuetify interface, run by Vitest (`npm test` in `GUI/`, or
`python run_tests.py --gui`). Each component is mounted in a fake browser (happy-dom), with Vuetify and the
Nuxt functions, but **without Electron or the Python server**: the Electron file-selection windows
(`window.electronAPI`), the server (`fetch`) and the progress socket (`socket.io-client`) are replaced by
fakes that give known answers. Duration: a few seconds.

| File | What it checks |
|---|---|
| `tabs.test.js` | each tab: each switch and each field changes the right setting, and only that one; default values; choice of files and folder; project reset only for a FragHub folder |
| `progress.test.js` | progress screen: server messages (steps, deletions, progress), task frozen in green, lost or late message, end of run and HTML report, STOP button |
| `application.test.js` | main window: tabs, default settings, START sends all settings to the server, message and return to the settings if the server refuses or does not answer, START blocked by an invalid entry |
| `decimal.test.js` | reading of typed numbers (decimal comma, rejected entries) and of the server error messages |

`tests/test_interface.py` (pytest) checks the link with Python: each interface setting is expected by
the server (and vice versa), and the interface and the command line have the same default values.

Example of a tab test:

```js
it('each switch only changes its own format', async () => {
  const w = await mountSuspended(OutputSettingTab)        // mounts the tab
  await w.findAll('input[type="checkbox"]')[0].setValue(false)
  expect(parameters.value.csv).toBe(0.0)                   // setting sent to the server
})
```

- `mountSuspended` mounts a component with Nuxt and Vuetify; `w.find(...)` / `w.findAll(...)` look for an element,
  `setValue`, `trigger('click')` act on it, `w.text()` gives the displayed text.
- `resetParameters()` (in `GUI/tests/helpers.js`) resets the shared settings to their default values before
  each test.
- The interface tests do not test Electron (`GUI/electron/main.js`: windows, server startup).

## Writing a test

### In Python

Create, or extend, a `tests/test_<module>.py` file. Each function whose name starts with `test_` is a
test:

```python
import internal_database as idb

def test_empty_folder_counts_as_missing(tmp_path):
    ref = {"files": [{"name": "part_0000.parquet", "size": 10}]}
    (tmp_path / "datas" / "internal_databases.parquet").mkdir(parents=True)
    assert idb.local_state(str(tmp_path), ref) == "absente"
```

- `tmp_path` is a fresh temporary folder, provided by pytest to any test that asks for it as a parameter.
- `pytest.raises(Error, match="text")` checks that an error is indeed raised, with the right message.
- `monkeypatch` replaces a function for the duration of a test (for example `time.sleep`, so as not to wait).
- The shared settings and the small local HTTP server are in `tests/conftest.py`.

### In Rust

At the end of the `.rs` file of the tested module (real example, `normalizer/normalize_ms_level.rs`):

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    // Small helper: MS level read from a single raw value
    fn level(raw: &str) -> String {
        let mut m = HashMap::new();
        m.insert("MSLEVEL".to_string(), raw.to_string());
        normalize_ms_level(m)["MSLEVEL"].clone()
    }

    #[test]
    fn ms_level_reduced_to_the_digit() {
        assert_eq!(level("MS2"), "2");
        assert_eq!(level("MS2/MS3"), "2-3");
    }
}
```

- `#[cfg(test)]`: this block is compiled only for the tests, never into FragHub itself.
- `use super::*;` gives access to the whole module, including its private functions.
- `assert_eq!(actual, expected)` and `assert!(condition, "message")` are the checks.
- Function that takes the `py: Python` token (readers, sorting, pipeline steps): call it inside
  `crate::loaders::test_support::with_py(|py| ...)`, which starts the Python interpreter of the tests. The progress
  callbacks can stay `None`.
- Test input file: `crate::loaders::test_support::temp_file("test_name", "lib.mgf", content)`.
- Test that requests a stop (`crate::stop::request()`): first take `crate::stop::TEST_LOCK`, like the test in
  `stop.rs`. During the tests, a requested stop is seen only by the test that requested it: the other tests, which
  run at the same time, are not interrupted.

### The rules

- **One test, one behaviour**, with a name that says it: `valid_inchi_not_replaced_by_a_value_that_is_not_one`.
- **Real examples** when there are some: an excerpt of the MoNA or GNPS file that caused a problem, with its
  identifier (`MoNA022204`) in a comment.
- **Independent**: a test depends neither on another test, nor on the order, nor on the machine. It uses neither
  the Internet, nor the real database, nor the data of `DATAS/`.
- **Fast**: less than a second.
- **One fixed bug = one test** that failed before the fix and passes after it.

## When to run them

- after each code change, at least the relevant part (`--rust` or `--python`);
- before each commit and before each branch merge: `python run_tests.py`.

## Troubleshooting

| Message | Cause | Solution |
|---|---|---|
| `STATUS_DLL_NOT_FOUND` (`0xc0000135`) | `cargo test` run by hand without the PATH | go through `run_tests.py` |
| `RDKit C++ not found` | RDKit C++ is not in `~/rdkit_cpp` | install it, or give its folder in `RDKIT_PREFIX` |
| `No module named pytest` (or `httpx`, `pyarrow`) | test tools not installed | `uv sync` at the root |
| `Interface test tools missing` | Vitest not installed | `npm install` in `GUI/` |
| `Environment .venv not found` | project never installed | `uv sync` at the root |
| `The installed Rust engine (...) is older than ...` | Rust source modified since the last build | `python build_backend.py --rust-only` |
