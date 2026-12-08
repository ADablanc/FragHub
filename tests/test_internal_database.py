# -*- coding: utf-8 -*-
"""Tests of scripts/internal_database.py: state of the database on disk and download from Zenodo.

The download is tested with a small local HTTP server (see conftest.py) and a fake database of three
files: nothing goes through the Internet, nothing is written anywhere but in the test's temporary folder.
"""
import hashlib
import io
import json
import os
import zipfile

import pytest

import internal_database as idb

FILES = {"part_0000.parquet": b"A" * 1000, "part_0001.parquet": b"B" * 2000, "part_0002.parquet": b"C" * 10}


def make_archive(files=FILES):
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w", zipfile.ZIP_STORED) as z:
        for name, data in files.items():
            z.writestr(name, data)
    return buf.getvalue()


def write_reference(root, archive, url, files=FILES, **changes):
    """Writes datas/internal_database.json in a fake repository `root`, like make_archive.py."""
    ref = {"version": "2099-01-01", "doi": "10.5281/zenodo.1", "url": url, "size": len(archive),
           "sha256": hashlib.sha256(archive).hexdigest(),
           "files": [{"name": n, "size": len(d), "sha256": hashlib.sha256(d).hexdigest()} for n, d in files.items()]}
    ref.update(changes)
    os.makedirs(root / "datas", exist_ok=True)
    (root / "datas" / "internal_database.json").write_text(json.dumps(ref), encoding="utf-8")
    return ref


def db_dir(root):
    return root / "datas" / "internal_databases.parquet"


def install(root, files=FILES):
    os.makedirs(db_dir(root), exist_ok=True)
    for name, data in files.items():
        (db_dir(root) / name).write_bytes(data)


@pytest.fixture(autouse=True)
def no_wait(monkeypatch):
    # Between two download attempts, the module waits a few seconds: useless here
    monkeypatch.setattr(idb.time, "sleep", lambda s: None)


# --- Reference file ---

def test_reference_read(tmp_path):
    ref = write_reference(tmp_path, b"zip", "http://x/a.zip")
    assert idb.read_reference(str(tmp_path)) == ref


def test_reference_without_required_field(tmp_path):
    ref = write_reference(tmp_path, b"zip", "http://x/a.zip")
    del ref["sha256"]
    (tmp_path / "datas" / "internal_database.json").write_text(json.dumps(ref), encoding="utf-8")
    with pytest.raises(idb.InternalDatabaseError, match="sha256"):
        idb.read_reference(str(tmp_path))


def test_reference_unreadable(tmp_path):
    os.makedirs(tmp_path / "datas")
    (tmp_path / "datas" / "internal_database.json").write_text("{pas du json", encoding="utf-8")
    with pytest.raises(idb.InternalDatabaseError, match="unreadable"):
        idb.read_reference(str(tmp_path))


# --- State of the database on disk ---

def test_state_missing_reference_different(tmp_path):
    ref = write_reference(tmp_path, make_archive(), "http://x/a.zip")
    assert idb.local_state(str(tmp_path), ref) == "absente"
    os.makedirs(db_dir(tmp_path))
    assert idb.local_state(str(tmp_path), ref) == "absente"          # empty folder
    install(tmp_path)
    assert idb.local_state(str(tmp_path), ref) == "reference"
    (db_dir(tmp_path) / "part_0002.parquet").write_bytes(b"C" * 11)   # a different size
    assert idb.local_state(str(tmp_path), ref) == "differente"


def test_state_extra_file(tmp_path):
    ref = write_reference(tmp_path, make_archive(), "http://x/a.zip")
    install(tmp_path, {**FILES, "part_0003.parquet": b"D"})
    assert idb.local_state(str(tmp_path), ref) == "differente"


def test_state_single_parquet_file(tmp_path):
    ref = write_reference(tmp_path, make_archive(), "http://x/a.zip")
    db_dir(tmp_path).write_bytes(b"un parquet unique")   # accepted by the engine instead of the folder
    assert idb.local_state(str(tmp_path), ref) == "differente"


# --- Database present: never downloaded again nor modified ---

def test_reference_database_nothing_to_do(tmp_path, file_server):
    serve, url, handler = file_server
    write_reference(tmp_path, make_archive(), url)
    install(tmp_path)
    assert idb.ensure_internal_database(str(tmp_path), log=lambda m: None) == "reference"
    assert handler.requests == []


def test_different_database_kept_as_is(tmp_path, file_server):
    serve, url, handler = file_server
    write_reference(tmp_path, make_archive(), url)
    install(tmp_path, {"part_0000.parquet": "base recalculée".encode()})
    messages = []
    assert idb.ensure_internal_database(str(tmp_path), log=messages.append) == "differente"
    assert handler.requests == []
    assert (db_dir(tmp_path) / "part_0000.parquet").read_bytes() == "base recalculée".encode()
    assert "used as they are" in messages[0]


# --- Previously published version: replaced by the reference one ---

OLD = {"part_0000.parquet": b"a" * 900, "part_0001.parquet": b"b" * 1900}   # previous version (other sizes)


def previous(files=OLD, version="2098-01-01"):
    return [{"version": version, "doi": "10.5281/zenodo.0", "files": [{"name": n, "size": len(d)} for n, d in files.items()]}]


def test_state_old_published_version(tmp_path):
    ref = write_reference(tmp_path, make_archive(), "http://x/a.zip", previous_versions=previous())
    install(tmp_path, OLD)
    assert idb.local_state(str(tmp_path), ref) == "ancienne"
    assert idb.installed_previous_version(str(tmp_path), ref) == "2098-01-01"
    (db_dir(tmp_path) / "part_0000.parquet").write_bytes(b"a" * 901)   # modified: no longer a published version
    assert idb.local_state(str(tmp_path), ref) == "differente"


def test_old_version_replaced(tmp_path, file_server):
    serve, url, handler = file_server
    archive = make_archive()
    serve(archive)
    write_reference(tmp_path, archive, url, previous_versions=previous())
    install(tmp_path, OLD)
    messages = []
    assert idb.ensure_internal_database(str(tmp_path), log=messages.append) == "mise_a_jour"
    # New database only (the old one leaves no file), nothing else in datas/
    assert sorted(os.listdir(db_dir(tmp_path))) == sorted(FILES)
    for name, data in FILES.items():
        assert (db_dir(tmp_path) / name).read_bytes() == data
    assert sorted(os.listdir(tmp_path / "datas")) == ["internal_database.json", "internal_databases.parquet"]
    assert "2098-01-01" in messages[0] and "replaced" in messages[0]
    # At the next startup: nothing to do
    assert idb.ensure_internal_database(str(tmp_path), log=lambda m: None) == "reference"
    assert len(handler.requests) == 1


def test_update_impossible_old_database_kept(tmp_path):
    archive = make_archive()
    write_reference(tmp_path, archive, "http://127.0.0.1:9/archive.zip", previous_versions=previous())   # unreachable
    install(tmp_path, OLD)
    messages = []
    assert idb.ensure_internal_database(str(tmp_path), log=messages.append) == "ancienne"
    for name, data in OLD.items():
        assert (db_dir(tmp_path) / name).read_bytes() == data
    assert "in the meantime" in messages[-1]


def test_recomputed_database_never_replaced_even_with_previous_versions(tmp_path, file_server):
    serve, url, handler = file_server
    write_reference(tmp_path, make_archive(), url, previous_versions=previous())
    install(tmp_path, {"part_0000.parquet": "base recalculée".encode()})
    assert idb.ensure_internal_database(str(tmp_path), log=lambda m: None) == "differente"
    assert handler.requests == []


# --- Download ---

def test_full_download(tmp_path, file_server):
    serve, url, handler = file_server
    archive = make_archive()
    serve(archive)
    write_reference(tmp_path, archive, url)
    steps = []
    state = idb.ensure_internal_database(str(tmp_path), log=lambda m: None, progress=lambda s, d, t: steps.append(s))
    assert state == "telechargee"
    for name, data in FILES.items():
        assert (db_dir(tmp_path) / name).read_bytes() == data
    # neither partial archive nor temporary folder left behind
    assert sorted(os.listdir(tmp_path / "datas")) == ["internal_database.json", "internal_databases.parquet"]
    assert steps[0] == "download" and steps[-2:] == ["verify", "extract"]


def test_resume_after_interruption(tmp_path, file_server):
    serve, url, handler = file_server
    archive = make_archive()
    serve(archive)
    ref = write_reference(tmp_path, archive, url)
    part = tmp_path / "datas" / ("internal_database_%s.zip.part" % ref["version"])
    part.write_bytes(archive[:1500])   # interrupted download
    assert idb.ensure_internal_database(str(tmp_path), log=lambda m: None) == "telechargee"
    assert handler.requests == ["bytes=1500-"]
    assert (db_dir(tmp_path) / "part_0001.parquet").read_bytes() == FILES["part_0001.parquet"]


def test_server_without_resume_restarts_from_beginning(tmp_path, file_server):
    serve, url, handler = file_server
    archive = make_archive()
    serve(archive, accept_range=False)   # sends the whole file (200) despite the resume request
    ref = write_reference(tmp_path, archive, url)
    (tmp_path / "datas" / ("internal_database_%s.zip.part" % ref["version"])).write_bytes(b"debut abime")
    assert idb.ensure_internal_database(str(tmp_path), log=lambda m: None) == "telechargee"
    assert (db_dir(tmp_path) / "part_0000.parquet").read_bytes() == FILES["part_0000.parquet"]


def test_corrupted_archive_rejected_and_deleted(tmp_path, file_server):
    serve, url, handler = file_server
    archive = make_archive()
    serve(archive)
    ref = write_reference(tmp_path, archive, url, sha256="0" * 64)
    with pytest.raises(idb.InternalDatabaseError, match="SHA-256"):
        idb.ensure_internal_database(str(tmp_path), log=lambda m: None)
    assert not db_dir(tmp_path).exists()
    assert not (tmp_path / "datas" / ("internal_database_%s.zip.part" % ref["version"])).exists()


def test_archive_with_other_files_rejected(tmp_path, file_server):
    serve, url, handler = file_server
    archive = make_archive({"autre.parquet": b"X"})
    serve(archive)
    write_reference(tmp_path, archive, url)   # the reference announces part_0000..0002
    with pytest.raises(idb.InternalDatabaseError, match="files listed"):
        idb.ensure_internal_database(str(tmp_path), log=lambda m: None)
    assert not db_dir(tmp_path).exists()


def test_unreachable_server_message_with_link(tmp_path):
    archive = make_archive()
    write_reference(tmp_path, archive, "http://127.0.0.1:9/archive.zip")   # port 9: nobody listens
    with pytest.raises(idb.InternalDatabaseError) as e:
        idb.ensure_internal_database(str(tmp_path), log=lambda m: None)
    message = str(e.value)
    assert "https://doi.org/10.5281/zenodo.1" in message and "will resume the download" in message
    assert not db_dir(tmp_path).exists()


def test_not_enough_space(tmp_path, monkeypatch):
    write_reference(tmp_path, make_archive(), "http://x/a.zip", size=10 ** 12)
    monkeypatch.setattr(idb.shutil, "disk_usage", lambda p: type("U", (), {"free": 10 ** 9})())
    with pytest.raises(idb.InternalDatabaseError, match="not enough disk space"):
        idb.ensure_internal_database(str(tmp_path), log=lambda m: None)


def test_empty_folder_replaced_by_database(tmp_path, file_server):
    serve, url, handler = file_server
    archive = make_archive()
    serve(archive)
    write_reference(tmp_path, archive, url)
    os.makedirs(db_dir(tmp_path))   # folder present but without .parquet
    assert idb.ensure_internal_database(str(tmp_path), log=lambda m: None) == "telechargee"
    assert sorted(os.listdir(db_dir(tmp_path))) == sorted(FILES)
