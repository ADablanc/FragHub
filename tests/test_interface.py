# -*- coding: utf-8 -*-
"""Consistency between the interface (GUI/app/app.vue), the Python server (FragHub.py) and the command line.

The interface sends its settings to the server (POST /run-analysis), which validates them with FragHubParams. These
tests check, without launching the interface:
- that every interface setting is expected by the server, and vice versa;
- that the default settings of the interface are accepted by the server;
- that the interface and the command line (FragHub.py --cli) have the same default values: the same data
  set processed without changing anything gives the same result in both.
The tests of the interface itself (clicks, fields, progress screen) are in GUI/tests (Vitest).
"""
import json
import os
import re

import pytest

pytest.importorskip("fraghub_rust", reason="Rust engine not installed (python build_backend.py --rust-only)")
pytest.importorskip("fastapi", reason="FragHub dependencies not installed (uv sync)")

import FragHub as fh  # noqa: E402

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def interface_defaults():
    """Default settings of the interface: the object given to useState('parameters', ...) in app.vue."""
    with open(os.path.join(ROOT, "GUI", "app", "app.vue"), encoding="utf-8") as f:
        text = f.read()
    block = re.search(r"useState\('parameters',\s*\(\)\s*=>\s*\(\{(.*?)\}\)\)", text, re.S)
    assert block, "settings object not found in app.vue"
    values = {}
    for key, value in re.findall(r"^\s*(\w+)\s*:\s*(.+?),?\s*$", block.group(1), re.M):
        values[key] = json.loads(value.replace("'", '"'))
    assert len(values) > 10, "incomplete reading of the app.vue settings"
    return values


def cli_defaults():
    """Default values of FragHub.py --cli, converted as FragHub.py does (yes / no -> 1.0 / 0.0).
    Commented-out arguments (such as the disabled --write_perf_logs) are ignored."""
    with open(os.path.join(ROOT, "scripts", "FragHub.py"), encoding="utf-8") as f:
        text = f.read()
    values = {}
    for name, default in re.findall(r'^[ \t]*parser\.add_argument\("--(\w+)",[^\n]*?default=([^,)\n]+)', text, re.M):
        default = default.strip()
        if default in ("'yes'", '"yes"'):
            values[name] = 1.0
        elif default in ("'no'", '"no"'):
            values[name] = 0.0
        else:
            values[name] = float(default)
    assert len(values) > 10, "incomplete reading of the FragHub.py arguments"
    return values


def server_fields():
    """Names of the settings expected by the server (aliases included: "json" for json_enabled)."""
    return {(f.alias or name) for name, f in fh.FragHubParams.model_fields.items()}


def test_interface_settings_expected_by_server():
    gui = set(interface_defaults()) | {"input_db_names"}     # added by the INPUT tab when files are chosen
    assert gui == server_fields()


def test_default_settings_accepted_by_server():
    params = fh.FragHubParams(**dict(interface_defaults(), input_directory=["a.msp"], output_directory="sortie"))
    assert params.json_enabled == 1.0 and params.mzspeclib_json == 1.0


def test_same_default_values_as_command_line():
    gui, cli = interface_defaults(), cli_defaults()
    numeric = {k: v for k, v in gui.items() if isinstance(v, float)}
    assert set(numeric) == set(cli), "setting present in only one of the two: %s" % (set(numeric) ^ set(cli))
    assert {k: v for k, v in numeric.items() if cli[k] != v} == {}
