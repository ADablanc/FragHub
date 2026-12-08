# -*- coding: utf-8 -*-
"""
A single row per InChIKey in the internal database (datas/internal_databases.parquet).

Why: re-normalization neutralizes molecules; the charged PubChem forms ("Tafamidis(1-)",
"(2,5-Dimethylphenyl)azanium", "3-Amino-2-methylbenzoate") then end up with the InChIKey of the neutral molecule.
FragHub keeps the last row read for a key: so the name and ClassyFire classes of a molecule depended
on the order of the files ("Azithromycin" -> "CID 55185", ClassyFire classes lost).

In each group of rows with the same InChIKey, the row kept is, in order:
  1. the one that was already neutral BEFORE re-normalization (InChI of the old database without a /q or /p charge layer);
  2. otherwise the one that has ClassyFire classes;
  3. otherwise the one whose name is not an identifier ("CID 123", "SCHEMBL123"…);
  4. otherwise the first one in reading order.
If the row kept has no ClassyFire classes and another row of the group has some, it takes them over (same
molecule). Groups whose formulas differ are NOT touched: they are listed to be looked at.

"Classes only" rows: the database also contains rows that only have an InChIKey and classes (no structure,
no name, no formula: all of part_0015 and part of part_0014). When the same InChIKey also has a complete row,
the complete row is kept (chosen among the complete rows with the criteria above); it
takes over the ClassyFire classes of the "classes only" row if it has none, and that row is removed. An
empty formula facing a filled formula is therefore not a "different formula".

The old database (before re-normalization) is used for criterion 1. It is read from a folder (--old-dir) or from
the git history (--old-commit); with neither, criterion 1 is not applied. Since the database was
moved out of the repository (history rewritten, database published on Zenodo), it is no longer in the git history. The output is written into a NEW folder (temporary name then rename); the original database is not
modified. Files with no removed row and no class taken over are copied byte for byte.

Usage (from the project root, classifier environment for pyarrow):
  %USERPROFILE%\\rdkit_npc\\python.exe scripts\\build_dataset\\dedupe_db.py
Options: --input, --output (default scratch/dedupe_db/internal_databases.parquet), --old-dir FOLDER,
         --old-commit COMMIT, --dry-run (report only, no parquet written)
Log: <output>/_dedupe_journal.txt; removed rows: _dedupe_lignes_retirees.tsv;
classes taken over: _dedupe_classes_reprises.tsv; groups left alone: _dedupe_groupes_laisses.tsv
"""
import argparse
import csv
import io
import os
import re
import shutil
import subprocess
import sys
import time
from collections import defaultdict

if sys.platform == 'win32':
    # Conda environment started without activation: its DLLs are in Library\bin (see npclassifier_db.py)
    _dirs = [d for d in (os.path.join(sys.prefix, 'Library', 'bin'), sys.prefix) if os.path.isdir(d)]
    os.environ['PATH'] = os.pathsep.join(_dirs + [os.environ.get('PATH', '')])
    if hasattr(os, 'add_dll_directory'):
        for _d in _dirs:
            os.add_dll_directory(_d)

import numpy as np
import pyarrow as pa
import pyarrow.compute as pc
import pyarrow.parquet as pq

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
CLASSYFIRE = ("CLASSYFIRE_SUPERCLASS", "CLASSYFIRE_CLASS", "CLASSYFIRE_SUBCLASS")
NOT_FOUND = "NOT FOUND"
IDENTIFIER = re.compile(r"^(CID \d+|SID \d+|SCHEMBL\d+|CHEMBL\d+|ZINC\d+|MCULE-\d+|AKOS\d+)$", re.I)
CHARGE_LAYER = re.compile(r"/[qp][^/]")


def is_charged_inchi(inchi):
    """InChI with a charge layer (/q) or added / removed protons (/p). None if the InChI is missing."""
    if not inchi:
        return None
    return bool(CHARGE_LAYER.search(inchi))


def has_classyfire(values):
    return bool(values[0]) and values[0] != NOT_FOUND


def read_old(name, old_dir, commit):
    """NAME and INCHI of the old database (before re-normalization) for this file, or None if it cannot be found."""
    if not old_dir and not commit:
        return None
    try:
        if old_dir:
            source = os.path.join(old_dir, name)
        else:
            data = subprocess.run(["git", "show", "%s:datas/internal_databases.parquet/%s" % (commit, name)],
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE, check=True, cwd=ROOT).stdout
            source = io.BytesIO(data)
        t = pq.read_table(source, columns=["NAME", "INCHI"])
        return t.column("NAME").to_pylist(), t.column("INCHI").to_pylist()
    except Exception as e:  # file missing from the commit, git not found…
        print("  old database unreadable for %s: %s" % (name, str(e)[:200]))
        return None


def align(new_names, old_names):
    """For each row of the new database, the row of the old one. Re-normalization only REMOVED
    rows (molecules taking too long) and did not touch the names: we move forward in the old database skipping the rows
    whose name does not match. Returns None if the alignment is not consistent."""
    out, j, n_old = [], 0, len(old_names)
    for name in new_names:
        while j < n_old and old_names[j] != name:
            j += 1
        if j >= n_old:
            return None
        out.append(j)
        j += 1
    return out


def dictionary_column(values, field):
    """Column of the same type as the original column (index widened to uint32 if it is too small)."""
    if not pa.types.is_dictionary(field.type):
        return pa.array(values, type=field.type)
    arr = np.array([v if v is not None else "" for v in values], dtype=object)
    mask = np.array([v is None for v in values], dtype=bool)
    uniq, inverse = np.unique(arr, return_inverse=True)
    index_type = field.type.index_type
    limits = {pa.int8(): 127, pa.int16(): 32767, pa.int32(): 2 ** 31 - 1, pa.uint8(): 255, pa.uint16(): 65535}
    if len(uniq) > limits.get(index_type, 2 ** 32 - 1):
        index_type = pa.uint32()
    indices = pa.array(inverse.astype(np.int64), type=index_type, mask=mask if mask.any() else None)
    return pa.DictionaryArray.from_arrays(indices, pa.array(list(uniq), type=field.type.value_type))


def main():
    ap = argparse.ArgumentParser(description="A single row per InChIKey in the internal database.")
    ap.add_argument("--input", default=os.path.join(ROOT, "datas", "internal_databases.parquet"))
    ap.add_argument("--output", default=os.path.join(ROOT, "scratch", "dedupe_db", "internal_databases.parquet"))
    ap.add_argument("--old-commit", default=None, help="commit of the database BEFORE re-normalization (if it is in git)")
    ap.add_argument("--old-dir", default=None, help="old database in a folder (instead of git)")
    ap.add_argument("--dry-run", action="store_true", help="report only: no parquet written")
    a = ap.parse_args()
    if os.path.abspath(a.input) == os.path.abspath(a.output):
        sys.exit("The output must be a new folder: the original database is never modified.")
    os.makedirs(a.output, exist_ok=True)
    journal = open(os.path.join(a.output, "_dedupe_journal.txt"), "a", encoding="utf-8")

    def log(message):
        print(message)
        journal.write(time.strftime("%Y-%m-%d %H:%M:%S ") + message + "\n")
        journal.flush()

    t0 = time.time()
    names = sorted(f for f in os.listdir(a.input) if f.endswith(".parquet"))
    log("Input %s; output %s%s" % (a.input, a.output, "; REPORT ONLY (--dry-run)" if a.dry_run else ""))

    # 1. Keys present on several rows (whole database)
    keys = {f: pq.read_table(os.path.join(a.input, f), columns=["INCHIKEY"]).column("INCHIKEY").combine_chunks() for f in names}
    keys = {f: (k.dictionary_decode() if pa.types.is_dictionary(k.type) else k) for f, k in keys.items()}
    counts = pc.value_counts(pa.chunked_array([k.cast(pa.large_string()) for k in keys.values()]))
    dup_keys = set(k for k, n in zip(counts.field("values").to_pylist(), counts.field("counts").to_pylist()) if k and n > 1)
    total = sum(len(k) for k in keys.values())
    log("%d rows; %d InChIKeys present on several rows" % (total, len(dup_keys)))

    # 2. Details of the rows of these groups, in reading order (file, row)
    groups = defaultdict(list)   # key -> [row]
    no_old = []
    for f in names:
        rows = [i for i, k in enumerate(keys[f].to_pylist()) if k in dup_keys]
        if not rows:
            continue
        t = pq.read_table(os.path.join(a.input, f), columns=["INCHIKEY", "NAME", "FORMULA"] + list(CLASSYFIRE)).to_pydict()
        old = read_old(f, a.old_dir, a.old_commit)
        mapping = align(t["NAME"], old[0]) if old else None
        if old and mapping is None:
            print("  %s: alignment with the old database impossible" % f)
        if mapping is None:
            no_old.append(f)
        for i in rows:
            charged = is_charged_inchi(old[1][mapping[i]]) if mapping is not None else None
            groups[t["INCHIKEY"][i]].append({
                "file": f, "row": i, "name": t["NAME"][i] or "", "formula": t["FORMULA"][i] or "",
                "cf": tuple(t[c][i] for c in CLASSYFIRE), "charged": charged})
    if no_old:
        log("WARNING: old database unavailable for %s: criterion 1 (row already neutral) is not applied there" % ", ".join(no_old))

    # 3. Choice within each group
    drop = defaultdict(set)        # file -> rows to remove
    inherit = defaultdict(dict)    # file -> row -> ClassyFire classes taken over
    stats = defaultdict(int)
    out = a.output
    f_removed = open(os.path.join(out, "_dedupe_lignes_retirees.tsv"), "w", newline="", encoding="utf-8")
    f_inherit = open(os.path.join(out, "_dedupe_classes_reprises.tsv"), "w", newline="", encoding="utf-8")
    f_left = open(os.path.join(out, "_dedupe_groupes_laisses.tsv"), "w", newline="", encoding="utf-8")
    w_removed = csv.writer(f_removed, delimiter="\t", lineterminator="\n")
    w_inherit = csv.writer(f_inherit, delimiter="\t", lineterminator="\n")
    w_left = csv.writer(f_left, delimiter="\t", lineterminator="\n")
    w_removed.writerow(["INCHIKEY", "fichier", "ligne", "nom_retire", "nom_garde", "fichier_garde", "critere"])
    w_inherit.writerow(["INCHIKEY", "nom_garde"] + list(CLASSYFIRE) + ["nom_source", "autres_classes_differentes"])
    w_left.writerow(["INCHIKEY", "fichier", "ligne", "nom", "formule"])
    for key in sorted(groups):
        g = groups[key]
        # "Classes only" rows (no formula, no name): set aside when the group also has complete rows
        complete = [r for r in g if r["formula"] or r["name"]]
        classes_only = [r for r in g if not (r["formula"] or r["name"])] if complete else []
        candidates = complete or g
        if len(set(r["formula"] for r in candidates)) > 1:
            stats["groupes laissés (formules différentes)"] += 1
            for r in g:
                w_left.writerow([key, r["file"], r["row"], r["name"], r["formula"]])
            continue
        # Sort key: the best row first; reading order breaks ties (stable sort)
        rank = lambda r: (0 if r["charged"] is False else 1, 0 if has_classyfire(r["cf"]) else 1, 1 if IDENTIFIER.match(r["name"].strip()) else 0)
        ordered = sorted(candidates, key=rank) + classes_only
        best = ordered[0]
        ranks = [rank(r) for r in ordered[:len(candidates)]]
        if len(candidates) == 1:
            reason = "ligne complète (l'autre n'a que des classes)"
        elif ranks[0][0] < ranks[1][0]:
            reason = "déjà neutre avant la re-normalisation"
        elif ranks[0][1] < ranks[1][1]:
            reason = "a des classes ClassyFire"
        elif ranks[0][2] < ranks[1][2]:
            reason = "nom non identifiant"
        else:
            reason = "première dans l'ordre de lecture"
        if classes_only:
            stats["groupes avec une ligne « classes seules » retirée"] += 1
        stats["groupes traités"] += 1
        stats["critère : " + reason] += 1
        if best is not g[-1]:
            stats["groupes où la ligne gardée change (avant : la dernière lue)"] += 1
        for r in g:
            if r is not best:
                drop[r["file"]].add(r["row"])
                stats["lignes retirées"] += 1
                w_removed.writerow([key, r["file"], r["row"], r["name"], best["name"], best["file"], reason])
        if not has_classyfire(best["cf"]):
            donors = [r for r in ordered[1:] if has_classyfire(r["cf"])]
            if donors:
                inherit[best["file"]][best["row"]] = donors[0]["cf"]
                differing = len(set(r["cf"] for r in donors)) > 1
                stats["classes ClassyFire reprises d'une autre ligne"] += 1
                stats["  dont plusieurs lignes avec des classes différentes"] += differing
                w_inherit.writerow([key, best["name"]] + list(donors[0]["cf"]) + [donors[0]["name"], "oui" if differing else "non"])
    for h in (f_removed, f_inherit, f_left):
        h.close()
    for k in sorted(stats):
        log("  %-62s %d" % (k, stats[k]))

    # 4. Writing
    if a.dry_run:
        log("Report only: no parquet written. (%.0f s)" % (time.time() - t0))
        return
    written = 0
    for f in names:
        src, dst = os.path.join(a.input, f), os.path.join(out, f)
        if not drop[f] and not inherit[f]:
            shutil.copyfile(src, dst + ".tmp")
            os.replace(dst + ".tmp", dst)
            written += len(keys[f])
            log("%s: copied as is (%d rows)" % (f, len(keys[f])))
            continue
        table = pq.read_table(src)
        n = table.num_rows
        if inherit[f]:
            for c, column in enumerate(CLASSYFIRE):
                pos = table.schema.get_field_index(column)
                values = table.column(pos).to_pylist()
                for row, cf in inherit[f].items():
                    values[row] = cf[c]
                table = table.set_column(pos, table.schema.field(pos).name, dictionary_column(values, table.schema.field(pos)))
        if drop[f]:
            keep = np.ones(n, dtype=bool)
            keep[list(drop[f])] = False
            table = table.filter(pa.array(keep))
        pq.write_table(table, dst + ".tmp", compression="zstd", row_group_size=max(table.num_rows, 1))
        with open(dst + ".tmp", "rb") as handle:   # closed again before the rename (Windows)
            check = pq.ParquetFile(handle).metadata.num_rows
        if check != n - len(drop[f]):
            raise RuntimeError("%s: %d rows written instead of %d" % (f, check, n - len(drop[f])))
        os.replace(dst + ".tmp", dst)
        written += check
        log("%s: %d rows -> %d (%d removed, %d ClassyFire classes taken over)" % (f, n, check, len(drop[f]), len(inherit[f])))
    log("TOTAL: %d rows -> %d (%d removed); %.0f s" % (total, written, total - written, time.time() - t0))
    journal.close()


if __name__ == "__main__":
    main()
