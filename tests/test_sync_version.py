# -*- coding: utf-8 -*-
"""Tests of sync_version.py (version number copied throughout the project) and of small functions of build_utils.py."""
import shutil

import pytest

import build_utils
import sync_version


def test_repository_version_identical_everywhere():
    """The repository files all give the version of pyproject.toml, and each pattern finds its exact number
    of occurrences (a pattern broken by a change to a file would be reported here)."""
    version = sync_version.read_source_version()
    changed, problems = sync_version.sync(version, check_only=True, quiet=True)
    assert problems == [] and changed == []


@pytest.fixture
def project_copy(tmp_path, monkeypatch):
    """Copy of only the relevant files, in a temporary folder: sync_version works there instead of in the repository."""
    files = {"pyproject.toml"} | {rel for rel, _, _ in sync_version.TARGETS}
    for rel in files:
        dst = tmp_path / rel
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(sync_version.ROOT / rel, dst)
    monkeypatch.setattr(sync_version, "ROOT", tmp_path)
    monkeypatch.setattr(sync_version, "SOURCE", tmp_path / "pyproject.toml")
    return tmp_path


def test_new_version_copied_everywhere(project_copy):
    before = {rel: (project_copy / rel).read_bytes() for rel, _, _ in sync_version.TARGETS}
    sync_version.write_source_version("9.8.7")
    assert sync_version.read_source_version() == "9.8.7"
    changed, problems = sync_version.sync("9.8.7", quiet=True)
    assert problems == [] and sorted(changed) == sorted({rel for rel, _, _ in sync_version.TARGETS})
    for rel, old in before.items():
        new = (project_copy / rel).read_bytes()
        assert b"9.8.7" in new
        assert new.count(b"\r\n") == old.count(b"\r\n")   # original line endings kept (CRLF on Windows)
    # then everything is up to date
    assert sync_version.sync("9.8.7", check_only=True, quiet=True) == ([], [])


def test_check_only_writes_nothing(project_copy):
    before = {p: p.read_bytes() for p in project_copy.rglob("*") if p.is_file()}
    changed, problems = sync_version.sync("9.8.7", check_only=True, quiet=True)
    assert changed and problems == []
    assert {p: p.read_bytes() for p in project_copy.rglob("*") if p.is_file()} == before


def test_pattern_finding_nothing_reported(project_copy):
    readme = project_copy / "README.md"
    readme.write_text("# Autre titre\n", encoding="utf-8")
    changed, problems = sync_version.sync("2.0.0", check_only=True, quiet=True)
    assert any(p.startswith("README.md: 0 occurrence") for p in problems)


@pytest.mark.parametrize("seconds, text", [(5, "5 s"), (59.9, "59 s"), (60, "1 min 00 s"), (3725, "62 min 05 s")])
def test_readable_duration(seconds, text):
    assert build_utils.format_duration(seconds) == text


def test_venv_executables():
    exe = build_utils.venv_bin("python")
    assert exe.parent.parent == build_utils.VENV_DIR
    assert exe.name == ("python.exe" if build_utils.IS_WINDOWS else "python")
