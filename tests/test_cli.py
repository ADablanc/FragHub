# -*- coding: utf-8 -*-
"""Command-line tests: FragHub.py --cli (arguments rejected before any processing) and run_tests.py.

The full command-line run is done by the end-to-end test (test_end_to_end.py): here, only
what stops before the internal database is loaded, so one or two seconds per test.
"""
import os
import subprocess
import sys

import pytest

pytest.importorskip("fraghub_rust", reason="Rust engine not installed (python build_backend.py --rust-only)")
pytest.importorskip("fastapi", reason="FragHub dependencies not installed (uv sync)")

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def launch(script, *args):
    env = dict(os.environ, PYTHONIOENCODING="utf-8")
    return subprocess.run([sys.executable, os.path.join(ROOT, script), *[str(a) for a in args]], cwd=ROOT, env=env,
                          capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=300)


def fraghub(*args):
    return launch(os.path.join("scripts", "FragHub.py"), "--cli", "--quiet", *args)


def test_no_readable_file(tmp_path):
    """Folder without any .msp / .mgf / .csv / .json / .jsonl file: message, code 1, and nothing is created."""
    (tmp_path / "input").mkdir()
    (tmp_path / "input" / "notes.txt").write_text("pas un spectre", encoding="utf-8")
    run = fraghub("--input_directory", tmp_path / "input", "--output_directory", tmp_path / "output")
    assert run.returncode == 1
    assert "[ERROR] No valid MS file" in run.stdout
    assert not (tmp_path / "output").exists()


def test_input_path_not_found(tmp_path):
    run = fraghub("--input_directory", tmp_path / "absent", "--output_directory", tmp_path / "output")
    assert run.returncode == 1
    assert "[WARNING] The specified path does not exist" in run.stdout
    assert not (tmp_path / "output").exists()


@pytest.mark.parametrize("arguments, message", [
    (["--input_directory", "x"], "--output_directory"),                                  # output folder missing
    (["--output_directory", "x"], "--input_directory"),                                  # input missing
    (["--input_directory", "x", "--output_directory", "y", "--csv", "peut-etre"], "--csv"),            # neither yes nor no
    (["--input_directory", "x", "--output_directory", "y", "--de_novo_ppm_tolerance", "dix"], "--de_novo_ppm_tolerance"),
    (["--input_directory", "x", "--output_directory", "y", "--option_inconnue", "1"], "--option_inconnue"),
])
def test_rejected_arguments(arguments, message):
    """Missing argument, value not in the list or unknown option: rejected (code 2), naming the faulty argument."""
    run = fraghub(*arguments)
    assert run.returncode == 2
    assert message in run.stderr


def test_run_tests_shows_commands_without_running_them():
    run = launch("run_tests.py", "--dry-run")
    assert run.returncode == 0, run.stdout + run.stderr
    assert "test --lib" in run.stdout and "-m pytest tests" in run.stdout
    # A single part, without the end-to-end test, with a filter on test names
    run = launch("run_tests.py", "--dry-run", "--python", "--fast", "adduct")
    assert run.returncode == 0, run.stdout + run.stderr
    assert "test --lib" not in run.stdout
    assert "-m pytest tests -k adduct -m not end_to_end" in run.stdout


def test_run_tests_help():
    run = launch("run_tests.py", "--help")
    assert run.returncode == 0
    assert "--fast" in run.stdout and "--dry-run" in run.stdout
