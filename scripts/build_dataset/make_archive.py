# -*- coding: utf-8 -*-
"""
Builds the archive of the FragHub internal database, to be published on Zenodo.

The database is not in the git repository: FragHub downloads it from Zenodo when it is missing
(scripts/internal_database.py), based on the reference file datas/internal_database.json.

The archive contains the part_XXXX.parquet files as they are (no compression: they are already compressed), in
name order and with a fixed date: the same database gives the same archive and the same checksum, provided
the same Python version is used (the zip header written by Python varies a little from one version to another).
NOTHING IS UPLOADED: the script writes the archive and the reference file into scratch/.

Publishing a new version of the database:
  1. on Zenodo, open the database record, "New version": the number of the new record is reserved at once
     (it is in the draft address and in its DOI);
  2. python scripts/build_dataset/make_archive.py --version YYYY-MM-DD --record NUMBER
  3. upload scratch/internal_database/internal_database_<version>.zip to the draft, publish;
  4. copy scratch/internal_database/internal_database_<version>.json over datas/internal_database.json, commit.

Options: --base FOLDER (default datas/internal_databases.parquet), --output FOLDER (default scratch/internal_database)
Python 3.7 or later, no dependencies.
"""
import argparse
import hashlib
import json
import os
import re
import sys
import zipfile

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
BLOCK = 8 * 1024 * 1024


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(BLOCK), b""):
            h.update(block)
    return h.hexdigest()


def previous_versions(new_version):
    """
    Versions published before this one, taken from datas/internal_database.json (the version it describes, then its
    "previous_versions" list): FragHub thereby recognizes an old published database and replaces it with the new one
    (scripts/internal_database.py). Only the file names and sizes are used.
    """
    try:
        with open(os.path.join(ROOT, "datas", "internal_database.json"), encoding="utf-8") as f:
            current = json.load(f)
    except (OSError, ValueError):
        return []
    out = []
    for v in [current] + current.get("previous_versions", []):
        if v.get("version") and v.get("version") != new_version and v.get("version") not in [o["version"] for o in out]:
            out.append({"version": v["version"], "doi": v.get("doi", ""),
                        "files": [{"name": f["name"], "size": f["size"]} for f in v.get("files", [])]})
    return out


def main():
    ap = argparse.ArgumentParser(description="Builds the archive of the FragHub internal database.")
    ap.add_argument("--base", default=os.path.join(ROOT, "datas", "internal_databases.parquet"))
    ap.add_argument("--version", required=True, help="database version, for example 2026-11-12")
    ap.add_argument("--record", help="Zenodo record number (reserved as soon as the draft exists); without it, address and DOI stay empty")
    ap.add_argument("--output", default=os.path.join(ROOT, "scratch", "internal_database"))
    a = ap.parse_args()
    if not re.match(r"^[0-9A-Za-z][0-9A-Za-z._-]*$", a.version):
        sys.exit("Version rejected (letters, digits, dot, hyphen, underscore): %s" % a.version)
    if a.record and not a.record.isdigit():
        sys.exit("--record expects the Zenodo record number (digits): %s" % a.record)
    names = sorted(f for f in os.listdir(a.base) if re.match(r"^part_\d{4}\.parquet$", f))
    if not names:
        sys.exit("No part_XXXX.parquet file in %s" % a.base)
    other = sorted(f for f in os.listdir(a.base) if f not in names)
    if other:
        print("Left out of the archive: %s" % ", ".join(other))

    os.makedirs(a.output, exist_ok=True)
    name = "internal_database_%s.zip" % a.version
    dst = os.path.join(a.output, name)
    files = []
    with zipfile.ZipFile(dst + ".tmp", "w", zipfile.ZIP_STORED, allowZip64=True) as z:
        for f in names:
            src = os.path.join(a.base, f)
            info = zipfile.ZipInfo(f, date_time=(1980, 1, 1, 0, 0, 0))   # fixed date: reproducible archive
            info.compress_type = zipfile.ZIP_STORED
            info.external_attr = 0o644 << 16
            with open(src, "rb") as i, z.open(info, "w", force_zip64=True) as o:
                for block in iter(lambda: i.read(BLOCK), b""):
                    o.write(block)
            files.append({"name": f, "size": os.path.getsize(src), "sha256": sha256(src)})
            print("  %s added (%d bytes)" % (f, files[-1]["size"]), flush=True)

    # re-read: each file of the archive must be identical to its source
    with zipfile.ZipFile(dst + ".tmp") as z:
        if z.namelist() != names:
            raise RuntimeError("unexpected list of files in the archive")
        for entry in files:
            h = hashlib.sha256()
            with z.open(entry["name"]) as i:
                for block in iter(lambda: i.read(BLOCK), b""):
                    h.update(block)
            if h.hexdigest() != entry["sha256"]:
                raise RuntimeError("%s: archive content differs from the source" % entry["name"])
    os.replace(dst + ".tmp", dst)

    url = "https://zenodo.org/records/%s/files/%s?download=1" % (a.record, name) if a.record else ""
    doi = "10.5281/zenodo.%s" % a.record if a.record else ""
    reference = {"version": a.version, "doi": doi, "url": url, "size": os.path.getsize(dst), "sha256": sha256(dst), "files": files,
                 "previous_versions": previous_versions(a.version)}
    ref_path = os.path.join(a.output, "internal_database_%s.json" % a.version)
    with open(ref_path, "w", encoding="utf-8", newline="\n") as f:
        json.dump(reference, f, indent=2)
        f.write("\n")

    print("\nArchive   : %s (%d bytes, %d files, re-read and identical to the sources)" % (dst, reference["size"], len(files)))
    print("SHA-256   : %s" % reference["sha256"])
    print("Reference : %s" % ref_path)
    if a.record:
        print("After publishing on Zenodo, copy the reference over datas/internal_database.json and commit.")
    else:
        print("Without --record: the address and DOI of the reference are empty, to be filled in before copying it into datas/.")


if __name__ == "__main__":
    main()
