# -*- coding: utf-8 -*-
"""
Adds to the internal database the molecules of the spectra that are not in it yet.

Reads the CSV outputs of a full FragHub run (KEPT spectra, experimental and in silico), keeps the molecules
whose InChIKey is missing from the database, and writes for them a NEW database file (part_XXXX.parquet):
  - INCHIKEY, INCHI, SMILES, FORMULA, EXACTMASS, AVERAGEMASS: those FragHub has just computed (same RDKit
    processing as the re-normalized database); if a key has several spellings in the run, the most frequent one;
  - NAME: the most frequent name among the spectra of the molecule (on a tie, the first one met);
  - NPCLASS_*: COCONUT classes if the full InChIKey is there, otherwise the NP-Classifier model (see npclassifier_db.py,
    RDKit 2020.03.6 required); unreadable SMILES -> "NOT FOUND";
  - CLASSYFIRE_*: no local model. Taken over from a database molecule that only differs by stereochemistry
    (same first InChIKey block = same atom connectivity, same protonation state), and only if all
    the classified neighbours in the database give the same classes; otherwise empty.
The existing database files are not modified. Nothing is written in datas/: the file is written in the
output folder, to be copied afterwards.

Usage (from the project root):
  %USERPROFILE%\\rdkit_npc\\python.exe scripts\\build_dataset\\add_new_molecules.py --run C:\\...\\OUT_PC_FULL_3 --coconut C:\\...\\coconut_csv-11-2026.csv
Options: --input BASE (default datas/internal_databases.parquet), --output FOLDER (default scratch/new_molecules),
         --dry-run (counts and lists the new molecules, without classes or parquet)
Outputs: <output>/part_XXXX.parquet, _nouvelles_molecules.tsv (one line per molecule), _journal.txt
"""
import argparse
import csv
import glob
import os
import sys
import time
from collections import Counter

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import npclassifier_db as npc   # also sets the DLL path on Windows

import numpy as np
import pyarrow as pa
import pyarrow.parquet as pq

ROOT = npc.ROOT
FIELDS = ("INCHI", "SMILES", "FORMULA", "EXACTMASS", "AVERAGEMASS")
EMPTY = ("", "NOT FOUND", "nan", "None")
CLASSYFIRE = ("CLASSYFIRE_SUPERCLASS", "CLASSYFIRE_CLASS", "CLASSYFIRE_SUBCLASS")


def classyfire_from_neighbours(base_dir, names, keys):
    """
    ClassyFire classes taken over from the neighbours in the database: same first block (14 letters) and same protonation
    (last letter), different stereochemistry. Returns new key -> (classes, database key used), and the
    number of molecules whose neighbours contradict each other (left empty).
    """
    wanted = {k[:14] for k in keys}
    found = {}   # (first block, protonation) -> {classes: first database key that has them}
    for f in names:
        t = pq.read_table(os.path.join(base_dir, f), columns=["INCHIKEY"] + list(CLASSYFIRE))
        cols = [t.column(i).to_pylist() for i in range(4)]
        for k, a, b, c in zip(*cols):
            if not k or k[:14] not in wanted or a is None or a in EMPTY:
                continue
            found.setdefault((k[:14], k[25:]), {}).setdefault((a, b, c), k)
    inherited, conflicts = {}, 0
    for k in keys:
        options = found.get((k[:14], k[25:]))
        if not options:
            continue
        if len(options) > 1:
            conflicts += 1
            continue
        (cf, source), = options.items()
        inherited[k] = (cf, source)
    return inherited, conflicts


def most_common_first(counter):
    """Most frequent value; on a tie, the first one met (Counter keeps insertion order)."""
    best, best_n = None, 0
    for value, n in counter.items():
        if n > best_n:
            best, best_n = value, n
    return best


def read_run(run_dir, base_keys):
    """Molecules of the kept spectra missing from the database: key -> counters. Also returns counts."""
    csv.field_size_limit(2 ** 31 - 1)
    new, stats = {}, Counter()
    files = sorted(glob.glob(os.path.join(run_dir, "CSV", "*", "*.csv")))
    if not files:
        sys.exit("No CSV file in %s" % os.path.join(run_dir, "CSV"))
    for path in files:
        label = os.path.basename(path)[:-4]
        with open(path, newline="", encoding="utf-8") as h:
            r = csv.reader(h, delimiter=";")
            head = next(r, None)
            if not head:
                continue
            pos = {c: i for i, c in enumerate(head)}
            missing = [c for c in ("INCHIKEY", "NAME", "FILENAME") + FIELDS if c not in pos]
            if missing:
                sys.exit("%s: missing columns: %s" % (path, ", ".join(missing)))
            for row in r:
                stats["spectres"] += 1
                key = row[pos["INCHIKEY"]].strip()
                if key in EMPTY:
                    stats["spectres sans InChIKey"] += 1
                    continue
                if key in base_keys:
                    stats["spectres dont la molécule est dans la base"] += 1
                    continue
                stats["spectres dont la molécule est nouvelle"] += 1
                m = new.get(key)
                if m is None:
                    m = new[key] = {"n": 0, "NAME": Counter(), "files": Counter(), "libs": Counter()}
                    for f in FIELDS:
                        m[f] = Counter()
                m["n"] += 1
                m["files"][row[pos["FILENAME"]]] += 1
                m["libs"][label] += 1
                name = row[pos["NAME"]].strip()
                if name not in EMPTY:
                    m["NAME"][name] += 1
                for f in FIELDS:
                    v = row[pos[f]].strip()
                    if v not in EMPTY:
                        m[f][v] += 1
        print("  %-28s read (%d new molecules so far)" % (label, len(new)), flush=True)
    return new, stats


def to_float(text):
    try:
        return float(text)
    except (TypeError, ValueError):
        return None


def column(values, field):
    """Column of the database type (dictionary, text or number)."""
    if pa.types.is_dictionary(field.type):
        return npc.dictionary_column(values, field)
    if pa.types.is_floating(field.type):
        return pa.array([to_float(v) for v in values], type=field.type)
    return pa.array(values, type=field.type)


def main():
    ap = argparse.ArgumentParser(description="Adds the new molecules of a run to the internal database.")
    ap.add_argument("--run", required=True, help="output folder of a full FragHub run")
    ap.add_argument("--coconut", help="coconut_csv-11-2026.csv (required except with --dry-run)")
    ap.add_argument("--input", default=os.path.join(ROOT, "datas", "internal_databases.parquet"))
    ap.add_argument("--output", default=os.path.join(ROOT, "scratch", "new_molecules"))
    ap.add_argument("--dry-run", action="store_true")
    a = ap.parse_args()
    if not a.dry_run:
        if not a.coconut:
            sys.exit("--coconut is required (except with --dry-run).")
        version = npc.check_rdkit()
    os.makedirs(a.output, exist_ok=True)
    journal = open(os.path.join(a.output, "_journal.txt"), "a", encoding="utf-8")

    def log(message):
        print(message)
        journal.write(time.strftime("%Y-%m-%d %H:%M:%S ") + message + "\n")
        journal.flush()

    t0 = time.time()
    names = sorted(f for f in os.listdir(a.input) if f.endswith(".parquet"))
    new_name = "part_%04d.parquet" % (max(int(f[5:9]) for f in names) + 1)
    base_keys = set()
    for f in names:
        base_keys.update(k for k in pq.read_table(os.path.join(a.input, f), columns=["INCHIKEY"]).column(0).to_pylist() if k)
    log("Database %s: %d files, %d InChIKeys; run %s%s" % (a.input, len(names), len(base_keys), a.run, "; REPORT ONLY" if a.dry_run else ""))

    new, stats = read_run(a.run, base_keys)
    for k in ("spectres", "spectres sans InChIKey", "spectres dont la molécule est dans la base", "spectres dont la molécule est nouvelle"):
        log("  %-45s %d" % (k, stats[k]))
    keys = sorted(new)
    several = {f: sum(1 for k in keys if len(new[k][f]) > 1) for f in ("NAME",) + FIELDS}
    no_structure = sum(1 for k in keys if not new[k]["SMILES"])
    log("New molecules: %d (without SMILES: %d); several spellings in the run: %s"
        % (len(keys), no_structure, ", ".join("%s %d" % kv for kv in several.items())))
    libs = Counter()
    for k in keys:
        libs.update(new[k]["libs"].keys())
    log("Per library (a molecule can be in several): %s" % ", ".join("%s %d" % kv for kv in libs.most_common()))
    sources = Counter()
    for k in keys:
        sources.update(new[k]["files"].keys())
    log("Per input file: %s" % ", ".join("%s %d" % kv for kv in sources.most_common(15)))

    rows = {c: [] for c in ("INCHIKEY", "NAME") + FIELDS}
    for k in keys:
        rows["INCHIKEY"].append(k)
        rows["NAME"].append(most_common_first(new[k]["NAME"]) or "")
        for f in FIELDS:
            rows[f].append(most_common_first(new[k][f]))

    inherited, conflicts = classyfire_from_neighbours(a.input, names, keys)
    log("ClassyFire taken over from a database neighbour (only stereochemistry differs): %d molecules; neighbours disagreeing, left empty: %d"
        % (len(inherited), conflicts))

    classes = [(None, None, None)] * len(keys)
    source = [""] * len(keys)
    if not a.dry_run:
        clf = npc.NPClassifier()
        coco, _ = npc.read_coconut(a.coconut, clf.index)
        todo = []
        for i, k in enumerate(keys):
            if k in coco and rows["SMILES"][i]:
                classes[i], source[i] = coco[k], "COCONUT"
            else:
                todo.append(i)
        log("RDKit %s; COCONUT: %d molecules; model: %d" % (version, len(keys) - len(todo), len(todo)))
        unreadable = 0
        for b in range(0, len(todo), 2000):
            part = todo[b:b + 2000]
            sparse = npc.fingerprints_sparse([rows["SMILES"][i] or "" for i in part])
            ok = [(i, fp) for i, fp in zip(part, sparse) if fp is not None]
            for i in part:
                classes[i], source[i] = (npc.NOT_FOUND,) * 3, "SMILES illisible"
            unreadable += len(part) - len(ok)
            for c in range(0, len(ok), npc.BATCH):
                chunk = ok[c:c + npc.BATCH]
                for (i, _), res in zip(chunk, clf.classify_batch(npc.dense_batch([fp for _, fp in chunk]))):
                    classes[i], source[i] = res, "modèle"
            print("\r  %d/%d molecules classified by the model" % (min(b + 2000, len(todo)), len(todo)), end="", flush=True)
        print()
        log("SMILES unreadable by RDKit 2020 (classes \"NOT FOUND\"): %d" % unreadable)
        log("Pathways: %s" % ", ".join("%s %d" % kv for kv in Counter(c[0] for c in classes).most_common(10)))

    listing = os.path.join(a.output, "_nouvelles_molecules.tsv")
    with open(listing, "w", newline="", encoding="utf-8") as h:
        w = csv.writer(h, delimiter="\t", lineterminator="\n")
        w.writerow(["INCHIKEY", "spectres", "NAME", "autres_noms", "FORMULA", "SMILES", "bibliotheques", "fichiers_entree",
                    "source_classes", "NPCLASS_PATHWAY", "NPCLASS_SUPERCLASS", "NPCLASS_CLASS", "classyfire_repris_de"] + list(CLASSYFIRE))
        for i, k in enumerate(keys):
            m = new[k]
            w.writerow([k, m["n"], rows["NAME"][i], len(m["NAME"]) - 1 if m["NAME"] else 0, rows["FORMULA"][i] or "", rows["SMILES"][i] or "",
                        "|".join(sorted(m["libs"])), "|".join(sorted(m["files"])), source[i]] + [c or "" for c in classes[i]]
                       + ([inherited[k][1]] + [c or "" for c in inherited[k][0]] if k in inherited else ["", "", "", ""]))
    log("List written: %s" % listing)
    if a.dry_run:
        log("Report only: no parquet written. (%.0f s)" % (time.time() - t0))
        return

    schema = pq.read_schema(os.path.join(a.input, names[0]))
    data = dict(rows)
    for c, col in enumerate(npc.COLUMNS):
        data[col] = [cl[c] for cl in classes]
    for c, col in enumerate(CLASSYFIRE):
        data[col] = [inherited[k][0][c] if k in inherited else None for k in keys]
    arrays = []
    for field in schema:
        values = data.get(field.name)
        if values is None:
            values = [None] * len(keys)   # any other column: empty
        arrays.append(column(values, field))
    table = pa.Table.from_arrays(arrays, schema=pa.schema([pa.field(f.name, arr.type) for f, arr in zip(schema, arrays)], metadata=schema.metadata))
    dst = os.path.join(a.output, new_name)
    pq.write_table(table, dst + ".tmp", compression="zstd", row_group_size=max(table.num_rows, 1))
    with open(dst + ".tmp", "rb") as handle:
        written = pq.ParquetFile(handle).metadata.num_rows
    if written != len(keys):
        raise RuntimeError("%d rows written instead of %d" % (written, len(keys)))
    os.replace(dst + ".tmp", dst)
    log("%s: %d molecules written (%.0f s). To be copied into the database after checking." % (dst, written, time.time() - t0))
    journal.close()


if __name__ == "__main__":
    main()
