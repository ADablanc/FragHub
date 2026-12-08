# -*- coding: utf-8 -*-
"""Tests of scripts/perf_log.py: splitting of the run into tasks from the engine messages, and files written."""
import csv
import os

import pytest

import perf_log


@pytest.fixture(autouse=True)
def clean_log(monkeypatch, tmp_path):
    """Each test starts without a run in progress, and without a label or folder imposed by the environment."""
    monkeypatch.delenv("FRAGHUB_PERF_DIR", raising=False)
    monkeypatch.delenv("FRAGHUB_PERF_LABEL", raising=False)
    monkeypatch.setattr(perf_log, "_init", None)
    yield
    if perf_log._state is not None:
        perf_log._state.stop.set()
    perf_log._state = None


def read_csv(path):
    with open(path, encoding="utf-8-sig", newline="") as f:
        return list(csv.reader(f, delimiter=";"))


def test_nothing_recorded_without_run():
    perf_log.on_step("Parsing")
    perf_log.on_total(10)
    perf_log.on_progress(5)
    assert perf_log.finish() is None


def test_three_messages_complete_a_single_task():
    perf_log.start({})
    perf_log.on_step("Cleaning")
    # order varies between modules: total, label, unit
    perf_log.on_prefix("Cleaning spectra:")
    perf_log.on_total(100)
    perf_log.on_item_type("spectra")
    perf_log.on_progress(50)
    perf_log.on_progress(100)
    tasks = [t for t in perf_log._state.tasks if t.prefix != "(between two tasks)"]
    assert len(tasks) == 1
    t = tasks[0]
    assert (t.step, t.prefix, t.total, t.item_type, t.last_value, t.progress_events) == \
        ("Cleaning", "Cleaning spectra:", 100, "spectra", 100, 2)


def test_message_after_progress_opens_new_task():
    perf_log.start({})
    perf_log.on_prefix("Lecture")
    perf_log.on_total(10)
    perf_log.on_progress(10)
    perf_log.on_prefix("Écriture")          # already a progress: new task
    perf_log.on_total(20)
    perf_log.on_prefix("Writing deletion logs...")   # label already given: another new task
    prefixes = [t.prefix for t in perf_log._state.tasks if t.prefix != "(between two tasks)"]
    assert prefixes == ["Lecture", "Écriture", "Writing deletion logs..."]


def test_new_run_replaces_old_one():
    perf_log.start({"output_directory": "a"})
    old = perf_log._state
    perf_log.start({"output_directory": "b"})
    assert perf_log._state is not old and old.stop.is_set()


def test_log_files(tmp_path, monkeypatch):
    monkeypatch.setenv("FRAGHUB_PERF_LABEL", "essai")
    input_file = tmp_path / "input.msp"
    input_file.write_bytes(b"x" * 2 * 1024 * 1024)
    output_dir = tmp_path / "output"
    perf_log.record_init(1.5)
    perf_log.start({"output_directory": str(output_dir), "input_directory": [str(input_file)], "csv": 1.0})
    perf_log.on_step("Parsing")
    perf_log.on_prefix("Parsing MSP:")
    perf_log.on_total(3)
    perf_log.on_progress(3)
    perf_log.on_deletion("2 spectres supprimés : pics vides")
    perf_log.on_completion("Traitement terminé")
    txt = perf_log.finish()

    folder = output_dir / "PERF_LOGS"
    assert txt is not None and os.path.dirname(txt) == str(folder)
    names = sorted(os.listdir(folder))
    assert names[0] == "historique.csv" and names[1].startswith("perf_") and names[1].endswith("_essai.csv")
    text = open(txt, encoding="utf-8").read()
    assert "Status    : Traitement terminé" in text
    assert "input.msp (2 MB)" in text
    assert "csv=1.0" in text
    assert "2 spectres supprimés : pics vides" in text

    lines = read_csv(folder / names[1])
    assert lines[0][:3] == ["n", "step", "task"]
    assert lines[1][1] == "Startup" and lines[1][7] == "1,50"      # decimal comma for Excel in French
    parsing = [l for l in lines if l[2] == "Parsing MSP"][0]
    assert parsing[1] == "Parsing" and parsing[3] == "3" and parsing[5] == "3"

    history = read_csv(folder / "historique.csv")
    assert history[0][0] == "date" and history[1][1] == "essai" and history[1][2] == "Traitement terminé"


def test_history_appended_from_one_run_to_the_next(tmp_path):
    for _ in range(2):
        perf_log.start({"output_directory": str(tmp_path)})
        perf_log.finish("terminé")
    assert len(read_csv(tmp_path / "PERF_LOGS" / "historique.csv")) == 3   # header + 2 runs


def test_folder_imposed_by_environment(tmp_path, monkeypatch):
    monkeypatch.setenv("FRAGHUB_PERF_DIR", str(tmp_path / "logs"))
    perf_log.start({"output_directory": str(tmp_path / "output")})
    txt = perf_log.finish("ok")
    assert os.path.dirname(txt) == str(tmp_path / "logs")
    assert not (tmp_path / "output").exists()


def test_write_error_does_not_make_fraghub_fail(tmp_path, monkeypatch, capsys):
    perf_log.start({"output_directory": str(tmp_path)})
    monkeypatch.setattr(perf_log, "_write", lambda s, status: 1 / 0)
    assert perf_log.finish() is None
    assert "Could not write the log" in capsys.readouterr().out


def test_value_with_semicolon_quoted_in_csv(tmp_path):
    perf_log.start({"output_directory": str(tmp_path)})
    perf_log.on_prefix('Étape; avec "guillemets"')
    perf_log.on_total(1)
    perf_log.finish("ok")
    csv_path = [p for p in (tmp_path / "PERF_LOGS").iterdir() if p.name.startswith("perf_") and p.suffix == ".csv"][0]
    tasks = [l[2] for l in read_csv(csv_path)]
    assert 'Étape; avec "guillemets"' in tasks
