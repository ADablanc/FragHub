# -*- coding: utf-8 -*-
"""End-to-end test: a small real input set goes through the whole of FragHub, and each output file is compared,
byte for byte, with a recorded reference output.

The input set (tests/data/end_to_end/input): a few spectra from each source and each format read by
FragHub (MoNA MSP and JSON, GNPS JSON, MGF and MSP, MassBank MSP in NIST and RIKEN formats, MSMS-Public, MetaboAnalyst
CSV, MSnLib MGF, Spectraverse, JSON and JSONL, in silico spectra), plus the four MoNA Acyl-CoA of the
"inchi=1" bug. See the README.md of the folder.

The reference (tests/data/end_to_end/reference) is the output of a validated run. Any change that alters an
output (a name, a class, a peak, a removed spectrum...) makes this test fail, showing the first lines that
differ. If the change is intended, regenerate the reference and commit it together with the change:

    python -m pytest tests/test_end_to_end.py --update-reference

The run uses the COMPILED Rust engine installed in .venv: if a Rust source is newer, the test stops
and says so (fixture engine_up_to_date of conftest.py; recompile with python build_backend.py --rust-only).
The test needs the real internal database (datas/internal_databases.parquet, reference version): it is skipped
if it is missing. Names and classes come from the database: a new database version requires a new
reference (the test says so). Duration: one to two minutes (loading the database).
Run the other tests without it: python run_tests.py --python --fast
"""
import difflib
import os
import shutil
import subprocess
import sys

import pytest

import internal_database

pytestmark = pytest.mark.end_to_end

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DATA = os.path.join(ROOT, "tests", "data", "end_to_end")
INPUT = os.path.join(DATA, "input")
REFERENCE = os.path.join(DATA, "reference")
BASE_VERSION_FILE = "_database_version.txt"
# Output files that change from one run to the next without the result changing: not compared
IGNORED = ("PERF_LOGS",)


def ignored(rel):
    name = os.path.basename(rel)
    return (rel.split(os.sep)[0] in IGNORED or name.startswith("report_") and name.endswith(".html")
            or name == "updates.json")


def output_files(folder):
    found = {}
    for root, _, files in os.walk(folder):
        for f in files:
            rel = os.path.relpath(os.path.join(root, f), folder)
            if not ignored(rel) and rel != BASE_VERSION_FILE:
                found[rel.replace(os.sep, "/")] = os.path.join(root, f)
    return found


def first_differences(expected, actual, n=25):
    a = expected.decode("utf-8", "replace").splitlines()
    b = actual.decode("utf-8", "replace").splitlines()
    diff = list(difflib.unified_diff(a, b, "reference", "actual", lineterm="", n=0))
    return "\n".join(line[:300] for line in diff[:n]) + ("\n…" if len(diff) > n else "")


@pytest.fixture(scope="module")
def base_version():
    try:
        ref = internal_database.read_reference(ROOT)
    except internal_database.InternalDatabaseError as e:
        pytest.skip("database reference unreadable: %s" % e)
    if internal_database.local_state(ROOT, ref) != "reference":
        pytest.skip("internal database missing or different from the reference (python scripts/internal_database.py)")
    return ref["version"]


@pytest.fixture(scope="module")
def run_output(tmp_path_factory, base_version, engine_up_to_date):
    if not os.path.isdir(INPUT) or not os.listdir(INPUT):
        pytest.fail("input set missing: %s" % INPUT)
    out = tmp_path_factory.mktemp("fraghub_output")
    cmd = [sys.executable, os.path.join(ROOT, "scripts", "FragHub.py"), "--cli", "--quiet",
           "--input_directory", INPUT, "--output_directory", str(out), "--calculate_de_novo", "yes"]
    run = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True, encoding="utf-8", errors="replace",
                         timeout=1800)
    if run.returncode != 0:
        pytest.fail("FragHub failed (code %d):\n%s\n%s" % (run.returncode, run.stdout[-3000:], run.stderr[-3000:]))
    return str(out)


def test_outputs_identical_to_reference(run_output, base_version, request):
    actual = output_files(run_output)
    assert actual, "FragHub wrote no output file"

    if request.config.getoption("--update-reference"):
        shutil.rmtree(REFERENCE, ignore_errors=True)
        for rel, path in actual.items():
            dst = os.path.join(REFERENCE, *rel.split("/"))
            os.makedirs(os.path.dirname(dst), exist_ok=True)
            shutil.copyfile(path, dst)
        with open(os.path.join(REFERENCE, BASE_VERSION_FILE), "w", encoding="utf-8", newline="\n") as f:
            f.write(base_version + "\n")
        pytest.skip("reference regenerated (%d files): check the diff with git before committing" % len(actual))

    if not os.path.isdir(REFERENCE):
        pytest.fail("no reference yet: run once with --update-reference, check, then commit")
    with open(os.path.join(REFERENCE, BASE_VERSION_FILE), encoding="utf-8") as f:
        ref_version = f.read().strip()
    if ref_version != base_version:
        pytest.fail("the reference was made with database %s, the installed database is %s: regenerate the reference "
                    "(--update-reference) after checking the differences" % (ref_version, base_version))

    expected = output_files(REFERENCE)
    problems = []
    for rel in sorted(set(expected) - set(actual)):
        problems.append("file missing from the output: %s" % rel)
    for rel in sorted(set(actual) - set(expected)):
        problems.append("extra file in the output: %s" % rel)
    for rel in sorted(set(expected) & set(actual)):
        with open(expected[rel], "rb") as f:
            exp = f.read()
        with open(actual[rel], "rb") as f:
            act = f.read()
        if exp != act:
            problems.append("%s differs:\n%s" % (rel, first_differences(exp, act)))
    assert not problems, "\n\n".join(problems)


def test_mona_inchi_1_bug_fixed(run_output):
    """MoNA Acyl-CoA keep their original InChI and their key with stereochemistry (raw_metadata.rs)."""
    import csv
    csv.field_size_limit(2 ** 31 - 1)
    rows = []
    for path in output_files(run_output).values():
        if path.endswith(".csv") and os.sep + "CSV" + os.sep in path:
            with open(path, encoding="utf-8", newline="") as h:
                rows += [r for r in csv.DictReader(h, delimiter=";") if r.get("SPECTRUMID", "").startswith("MoNA02")]
    assert rows, "MoNA Acyl-CoA spectra missing from the output"
    by_id = {r["SPECTRUMID"]: r for r in rows}
    assert by_id["MoNA022204"]["INCHIKEY"] == "KQMZYOXOBSXMII-AJIKYXGBSA-N"
    assert all(r["INCHI"].startswith("InChI=1S/") and "/t" in r["INCHI"] for r in rows)
