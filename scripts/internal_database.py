# -*- coding: utf-8 -*-
"""
Internal molecule database: downloaded from Zenodo when it is not on disk.

The database (17 parquet files, about 1.1 GB) is no longer in the git repository. The file datas/internal_database.json
says which version is needed: archive address, size, SHA-256 checksum, list of files.

Rule: it is downloaded if datas/internal_databases.parquet contains no .parquet file, or if it is a
previous version published on Zenodo (same files and same sizes as one of the versions in "previous_versions"
in the reference): a new FragHub version that needs a new database then replaces it on the first
start. A database that is neither the reference nor a published version (database recomputed locally) is never
replaced or completed: this is only reported. To get the reference database back, delete the folder and
start again.

The download resumes where it stopped after an interruption. The archive is checked (size and SHA-256)
before being opened, then extracted into a temporary folder renamed at the end: so the database folder
only ever exists complete.

Direct use:            python scripts/internal_database.py            (downloads the database if it is missing)
                       python scripts/internal_database.py --check    (only says what state it is in)
Python standard library only.
"""
import hashlib
import json
import os
import shutil
import ssl
import sys
import time
import urllib.error
import urllib.request
import zipfile

REFERENCE_NAME = "internal_database.json"
DB_DIR_NAME = "internal_databases.parquet"
BLOCK = 4 * 1024 * 1024
ATTEMPTS = 5


class InternalDatabaseError(Exception):
    """The database is missing and could not be obtained (the message says what to do)."""


def _paths(base_dir):
    datas = os.path.join(base_dir, "datas")
    return datas, os.path.join(datas, REFERENCE_NAME), os.path.join(datas, DB_DIR_NAME)


def read_reference(base_dir):
    """Content of datas/internal_database.json."""
    _, ref_path, _ = _paths(base_dir)
    try:
        with open(ref_path, encoding="utf-8") as f:
            ref = json.load(f)
    except (OSError, ValueError) as e:
        raise InternalDatabaseError("Database reference file unreadable (%s): %s" % (ref_path, e))
    for key in ("version", "url", "size", "sha256", "files"):
        if key not in ref:
            raise InternalDatabaseError("%s: field \"%s\" missing." % (ref_path, key))
    return ref


def local_state(base_dir, ref):
    """
    State of the database on disk: "absente" (no .parquet), "reference" (same files and same sizes as
    the reference), "ancienne" (same files and same sizes as a previous published version, listed in
    "previous_versions" of the reference) or "differente" (anything else: database recomputed locally...).
    """
    _, _, db_dir = _paths(base_dir)
    if os.path.isfile(db_dir):
        return "differente"   # a single parquet file instead of the folder: accepted by the engine
    present = {}
    if os.path.isdir(db_dir):
        for name in os.listdir(db_dir):
            if name.endswith(".parquet"):
                present[name] = os.path.getsize(os.path.join(db_dir, name))
    if not present:
        return "absente"
    expected = {f["name"]: f["size"] for f in ref["files"]}
    if present == expected:
        return "reference"
    for old in ref.get("previous_versions", []):
        if present == {f["name"]: f["size"] for f in old.get("files", [])}:
            return "ancienne"
    return "differente"


def installed_previous_version(base_dir, ref):
    """Previous published version installed on disk (its "version" field), or None."""
    _, _, db_dir = _paths(base_dir)
    if not os.path.isdir(db_dir):
        return None
    present = {n: os.path.getsize(os.path.join(db_dir, n)) for n in os.listdir(db_dir) if n.endswith(".parquet")}
    for old in ref.get("previous_versions", []):
        if present and present == {f["name"]: f["size"] for f in old.get("files", [])}:
            return old.get("version", "?")
    return None


def _ssl_context():
    """System certificates, completed with those of certifi if it is installed (Python without a system store)."""
    context = ssl.create_default_context()
    try:
        import certifi
        context.load_verify_locations(certifi.where())
    except Exception:
        pass
    return context


def _sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(BLOCK), b""):
            h.update(block)
    return h.hexdigest()


def _download(ref, part_path, log, progress):
    """Downloads the archive into part_path, resuming from what is already there. Several attempts."""
    total = ref["size"]
    context = _ssl_context()
    last_error = None
    for attempt in range(1, ATTEMPTS + 1):
        done = os.path.getsize(part_path) if os.path.exists(part_path) else 0
        if done > total:
            os.remove(part_path)
            done = 0
        if done == total:
            return
        request = urllib.request.Request(ref["url"], headers={"User-Agent": "FragHub"})
        if done:
            request.add_header("Range", "bytes=%d-" % done)
        try:
            with urllib.request.urlopen(request, timeout=60, context=context) as response:
                resumed = response.status == 206
                if done and not resumed:
                    done = 0   # the server sends everything from the start
                last_shown, t0, start = 0.0, time.time(), done
                with open(part_path, "ab" if resumed else "wb") as out:
                    for block in iter(lambda: response.read(BLOCK), b""):
                        out.write(block)
                        done += len(block)
                        now = time.time()
                        if now - last_shown >= 2 or done == total:
                            last_shown = now
                            speed = (done - start) / max(now - t0, 1e-6) / 1e6
                            log("  internal database: %5.1f %%  (%d / %d MB, %.1f MB/s)" % (100.0 * done / total, done // 10 ** 6, total // 10 ** 6, speed))
                            if progress:
                                progress("download", done, total)
            if done == total:
                return
            last_error = "connection closed after %d bytes out of %d" % (done, total)
        except (urllib.error.URLError, OSError, ssl.SSLError) as e:
            last_error = str(e)
        log("  download interrupted (%s): attempt %d of %d" % (last_error, attempt, ATTEMPTS))
        time.sleep(min(5 * attempt, 20))
    raise InternalDatabaseError(last_error or "download impossible")


def ensure_internal_database(base_dir, log=print, progress=None):
    """
    Makes sure the internal database is on disk. Returns "reference", "differente", "telechargee" (database
    missing, installed), "mise_a_jour" (previous published version, replaced by the reference one) or
    "ancienne" (previous version kept because the update failed: FragHub works with it).
    progress, if given, is called with (step, bytes done, total bytes); the steps are "download",
    "verify" and "extract" (for the startup screen of the interface).
    Raises InternalDatabaseError (full message, with the link for a manual download) if the database is missing and
    cannot be obtained.
    """
    ref = read_reference(base_dir)
    state = local_state(base_dir, ref)
    if state == "reference":
        return state
    if state == "differente":
        log("Internal database: the files present are not those of reference version %s; they are used as they are." % ref["version"])
        return state

    if state == "ancienne":
        old_version = installed_previous_version(base_dir, ref)
        try:
            return _install(base_dir, ref, log, progress, old_version)
        except InternalDatabaseError as e:
            # No connection, no space...: the old database stays in use, the update will be retried at the
            # next start (the download resumes where it stopped)
            log("Internal database: the update from version %s to version %s could not be done; version %s "
                "is used in the meantime.\n%s" % (old_version, ref["version"], old_version, e))
            return "ancienne"
    return _install(base_dir, ref, log, progress, None)


def _install(base_dir, ref, log, progress, old_version):
    """Downloads, checks and installs the reference database (old_version: published version being replaced)."""
    datas, _, db_dir = _paths(base_dir)
    where = "https://doi.org/%s" % ref["doi"] if ref.get("doi") else ref["url"]
    manual = ("To install it by hand: download %s from %s and extract its .parquet files into %s"
              % (os.path.basename(ref["url"].split("?")[0]), where, db_dir))
    free = shutil.disk_usage(datas).free
    if free < 2 * ref["size"] + 200 * 10 ** 6:
        raise InternalDatabaseError("Internal database missing or old, and not enough disk space to download it "
                                    "(%.1f GB free, %.1f GB needed).\n%s" % (free / 1e9, (2 * ref["size"] + 200 * 10 ** 6) / 1e9, manual))
    if old_version:
        log("Internal database: installed version %s is replaced by version %s (%.2f GB, from Zenodo, only once)."
            % (old_version, ref["version"], ref["size"] / 1e9))
    else:
        log("Internal database missing: downloading version %s (%.2f GB) from Zenodo, only once." % (ref["version"], ref["size"] / 1e9))
    archive = os.path.join(datas, "internal_database_%s.zip" % ref["version"])
    part = archive + ".part"
    try:
        _download(ref, part, log, progress)
    except InternalDatabaseError as e:
        raise InternalDatabaseError("Internal database missing, and its download failed: %s\n"
                                    "Restarting FragHub will resume the download where it stopped.\n%s" % (e, manual))
    except OSError as e:
        raise InternalDatabaseError("Internal database missing, and cannot write to %s: %s\n%s" % (datas, e, manual))

    log("  checking the archive (SHA-256)...")
    if progress:
        progress("verify", ref["size"], ref["size"])
    if os.path.getsize(part) != ref["size"] or _sha256(part) != ref["sha256"]:
        os.remove(part)
        raise InternalDatabaseError("The downloaded archive is not the expected one (different size or SHA-256 checksum): "
                                    "it has been deleted. Restart FragHub to download it again.\n%s" % manual)

    if progress:
        progress("extract", ref["size"], ref["size"])
    tmp_dir = db_dir + ".tmp"
    shutil.rmtree(tmp_dir, ignore_errors=True)
    os.makedirs(tmp_dir)
    expected = {f["name"]: f["size"] for f in ref["files"]}
    with zipfile.ZipFile(part) as z:
        if sorted(z.namelist()) != sorted(expected):
            raise InternalDatabaseError("The archive does not contain the files listed in the reference.")
        for name in z.namelist():
            with z.open(name) as src, open(os.path.join(tmp_dir, name), "wb") as dst:
                shutil.copyfileobj(src, dst, BLOCK)   # zipfile checks the CRC of each file when reading
            if os.path.getsize(os.path.join(tmp_dir, name)) != expected[name]:
                raise InternalDatabaseError("%s: size differs from the reference after extraction." % name)
    old_dir = db_dir + ".old"
    try:
        if old_version:
            # Old published version: set aside, then deleted once the new one is in place
            shutil.rmtree(old_dir, ignore_errors=True)
            os.replace(db_dir, old_dir)
        elif os.path.isdir(db_dir):
            os.rmdir(db_dir)   # folder without .parquet; refused if it contains anything else
        os.replace(tmp_dir, db_dir)
    except OSError as e:
        if old_version and os.path.isdir(old_dir) and not os.path.exists(db_dir):
            os.replace(old_dir, db_dir)   # the old database is put back in place
        raise InternalDatabaseError("Database downloaded into %s, but it could not be moved into place (%s).\n"
                                    "Delete or empty the folder %s then restart: nothing will be downloaded again." % (tmp_dir, e, db_dir))
    shutil.rmtree(old_dir, ignore_errors=True)
    os.remove(part)
    if old_version:
        log("Internal database updated (%s -> %s): %d files in %s" % (old_version, ref["version"], len(expected), db_dir))
        return "mise_a_jour"
    log("Internal database installed: %d files in %s" % (len(expected), db_dir))
    return "telechargee"


if __name__ == "__main__":
    root = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))
    try:
        if "--check" in sys.argv:
            reference = read_reference(root)
            print("Reference version: %s; database on disk: %s" % (reference["version"], local_state(root, reference)))
        else:
            print("Internal database: %s" % ensure_internal_database(root))
    except InternalDatabaseError as error:
        sys.exit(str(error))
