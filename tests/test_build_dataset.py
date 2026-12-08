# -*- coding: utf-8 -*-
"""Tests of the internal database scripts (scripts/build_dataset): make_archive, dedupe_db, add_new_molecules and the
npclassifier_db functions that do not need RDKit.

Each test builds a small database of a few rows (same columns and same types as the real one) in its
temporary folder; the real database is never read.
"""
import csv
import hashlib
import json
import os
import sys
import zipfile

import pytest

pa = pytest.importorskip("pyarrow")
import pyarrow.parquet as pq  # noqa: E402

import add_new_molecules  # noqa: E402
import dedupe_db  # noqa: E402
import make_archive  # noqa: E402
import npclassifier_db as npc  # noqa: E402

TEXT = ["INCHIKEY", "INCHI", "SMILES", "FORMULA", "NAME"]
CLASSES = ["CLASSYFIRE_SUPERCLASS", "CLASSYFIRE_CLASS", "CLASSYFIRE_SUBCLASS",
           "NPCLASS_PATHWAY", "NPCLASS_SUPERCLASS", "NPCLASS_CLASS"]
COLUMNS = TEXT + ["EXACTMASS", "AVERAGEMASS"] + CLASSES
CF = ("Organoheterocyclic compounds", "Imidazopyrimidines", "Purines and purine derivatives")


def row(key, name="", formula="", inchi="", smiles="", cf=(None, None, None), npc_=(None, None, None), mass=None):
    return dict(zip(COLUMNS, [key, inchi, smiles, formula, name, mass, mass, *cf, *npc_]))


def write_part(path, rows):
    """One database file: text columns, masses as numbers, classes as dictionaries (like the real database)."""
    arrays, fields = [], []
    for c in COLUMNS:
        values = [r[c] for r in rows]
        if c in CLASSES:
            arr = pa.array(values, type=pa.string()).dictionary_encode()
            arr = arr.cast(pa.dictionary(pa.int8(), pa.string()))
        elif c in ("EXACTMASS", "AVERAGEMASS"):
            arr = pa.array(values, type=pa.float64())
        else:
            arr = pa.array(values, type=pa.string())
        arrays.append(arr)
        fields.append(pa.field(c, arr.type))
    pq.write_table(pa.Table.from_arrays(arrays, schema=pa.schema(fields)), str(path), compression="zstd")


def read(path):
    return pq.read_table(str(path)).to_pylist()


def run_main(module, monkeypatch, *args):
    monkeypatch.setattr(sys, "argv", [module.__name__ + ".py", *map(str, args)])
    return module.main()


# =====================================================================================================
# make_archive.py
# =====================================================================================================

@pytest.fixture
def base(tmp_path):
    d = tmp_path / "internal_databases.parquet"
    d.mkdir()
    (d / "part_0000.parquet").write_bytes(b"premier fichier")
    (d / "part_0001.parquet").write_bytes(b"second" * 100)
    (d / "notes.txt").write_text("hors archive")
    return d


def test_archive_and_reference(base, tmp_path, monkeypatch, capsys):
    out = tmp_path / "out"
    run_main(make_archive, monkeypatch, "--base", base, "--version", "2099-01-01", "--record", "123", "--output", out)
    z = out / "internal_database_2099-01-01.zip"
    ref = json.loads((out / "internal_database_2099-01-01.json").read_text(encoding="utf-8"))
    assert ref["url"] == "https://zenodo.org/records/123/files/internal_database_2099-01-01.zip?download=1"
    assert ref["doi"] == "10.5281/zenodo.123"
    assert ref["size"] == os.path.getsize(z) and ref["sha256"] == hashlib.sha256(z.read_bytes()).hexdigest()
    assert [f["name"] for f in ref["files"]] == ["part_0000.parquet", "part_0001.parquet"]
    assert ref["files"][0] == {"name": "part_0000.parquet", "size": 15,
                               "sha256": hashlib.sha256(b"premier fichier").hexdigest()}
    with zipfile.ZipFile(z) as archive:
        assert archive.namelist() == ["part_0000.parquet", "part_0001.parquet"]
        assert archive.read("part_0001.parquet") == b"second" * 100
        assert all(i.compress_type == zipfile.ZIP_STORED for i in archive.infolist())
    assert "notes.txt" in capsys.readouterr().out   # reported as left out of the archive


def test_reference_keeps_previously_published_versions(base, tmp_path, monkeypatch):
    # The current reference (2099-01-01) and its list become the previous versions of the new one
    root = tmp_path / "repo"
    (root / "datas").mkdir(parents=True)
    current = {"version": "2099-01-01", "doi": "10.5281/zenodo.2", "files": [{"name": "part_0000.parquet", "size": 5, "sha256": "x"}],
               "previous_versions": [{"version": "2098-01-01", "doi": "10.5281/zenodo.1", "files": [{"name": "part_0000.parquet", "size": 4}]}]}
    (root / "datas" / "internal_database.json").write_text(json.dumps(current), encoding="utf-8")
    monkeypatch.setattr(make_archive, "ROOT", str(root))
    run_main(make_archive, monkeypatch, "--base", base, "--version", "2099-02-01", "--output", tmp_path / "o")
    ref = json.loads((tmp_path / "o" / "internal_database_2099-02-01.json").read_text(encoding="utf-8"))
    assert ref["previous_versions"] == [
        {"version": "2099-01-01", "doi": "10.5281/zenodo.2", "files": [{"name": "part_0000.parquet", "size": 5}]},
        {"version": "2098-01-01", "doi": "10.5281/zenodo.1", "files": [{"name": "part_0000.parquet", "size": 4}]}]
    # Same version rebuilt (archive recomputed): it does not list itself
    run_main(make_archive, monkeypatch, "--base", base, "--version", "2099-01-01", "--output", tmp_path / "p")
    ref = json.loads((tmp_path / "p" / "internal_database_2099-01-01.json").read_text(encoding="utf-8"))
    assert [v["version"] for v in ref["previous_versions"]] == ["2098-01-01"]


def test_archive_reproducible(base, tmp_path, monkeypatch):
    sums = []
    for out in ("a", "b"):
        run_main(make_archive, monkeypatch, "--base", base, "--version", "v1", "--output", tmp_path / out)
        sums.append(hashlib.sha256((tmp_path / out / "internal_database_v1.zip").read_bytes()).hexdigest())
    assert sums[0] == sums[1]


def test_archive_without_record_number(base, tmp_path, monkeypatch):
    run_main(make_archive, monkeypatch, "--base", base, "--version", "v1", "--output", tmp_path / "o")
    ref = json.loads((tmp_path / "o" / "internal_database_v1.json").read_text(encoding="utf-8"))
    assert ref["url"] == "" and ref["doi"] == ""


@pytest.mark.parametrize("args, message", [
    (["--version", "../x"], "Version rejected"),
    (["--version", "v1", "--record", "abc"], "--record"),
])
def test_archive_rejected_arguments(base, tmp_path, monkeypatch, args, message):
    with pytest.raises(SystemExit, match=message):
        run_main(make_archive, monkeypatch, "--base", base, "--output", tmp_path / "o", *args)


def test_archive_empty_database(tmp_path, monkeypatch):
    (tmp_path / "empty").mkdir()
    with pytest.raises(SystemExit, match="No part_XXXX"):
        run_main(make_archive, monkeypatch, "--base", tmp_path / "empty", "--version", "v1", "--output", tmp_path / "o")


# =====================================================================================================
# dedupe_db.py
# =====================================================================================================

def test_inchi_charge_layer():
    assert dedupe_db.is_charged_inchi("InChI=1S/C2H4O2/c1-2(3)4/h1H3,(H,3,4)/p-1") is True
    assert dedupe_db.is_charged_inchi("InChI=1S/C5H11N/c1-6/q+1") is True
    assert dedupe_db.is_charged_inchi("InChI=1S/C2H4O2/c1-2(3)4/h1H3,(H,3,4)") is False
    assert dedupe_db.is_charged_inchi("") is None and dedupe_db.is_charged_inchi(None) is None


def test_alignment_with_old_database():
    assert dedupe_db.align(["a", "c"], ["a", "b", "c"]) == [0, 2]      # row removed by the re-normalisation
    assert dedupe_db.align(["a", "a"], ["a", "x", "a"]) == [0, 2]
    assert dedupe_db.align(["z"], ["a", "b"]) is None


def test_dictionary_column_widened_if_too_many_values():
    field = pa.field("C", pa.dictionary(pa.int8(), pa.string()))
    values = ["v%d" % i for i in range(300)] + [None]
    col = dedupe_db.dictionary_column(values, field)
    assert col.type.index_type == pa.uint32() and col.to_pylist() == values
    small = dedupe_db.dictionary_column(["a", None, "a"], field)
    assert small.type.index_type == pa.int8() and small.to_pylist() == ["a", None, "a"]


@pytest.fixture
def base_with_duplicates(tmp_path):
    d = tmp_path / "base"
    d.mkdir()
    write_part(d / "part_0000.parquet", [
        row("KEYCLASSES-A", "CID 123", "C9H8O4"),                       # no classes: loses against the classified row
        row("KEYNOMIDEN-A", "Caffeine", "C8H10N4O2"),                   # real name: kept against SCHEMBL
        row("KEYFORMULE-A", "Mol A", "C2H6O"),                          # different formulas: group left alone
        row("KEYCLASSEU-A", "Adenine", "C5H5N5"),                       # complete, takes the classes of the "classes only" row
        row("KEYPREMIER-A", "Premier", "CH4"),                          # tie: the first one read wins
        row("KEYSEULE000-A", "Unique", "H2O"),
    ])
    write_part(d / "part_0001.parquet", [
        row("KEYCLASSES-A", "Aspirin", "C9H8O4", cf=CF),
        row("KEYNOMIDEN-A", "SCHEMBL42", "C8H10N4O2"),
        row("KEYFORMULE-A", "Mol B", "C2H6S"),
        row("KEYCLASSEU-A", cf=CF),                                     # "classes only" row
        row("KEYPREMIER-A", "Second", "CH4"),
    ])
    write_part(d / "part_0002.parquet", [row("KEYAUTRE0000-A", "Autre", "N2")])
    return d


def test_deduplication(base_with_duplicates, tmp_path, monkeypatch):
    before = {f: (base_with_duplicates / f).read_bytes() for f in os.listdir(base_with_duplicates)}
    out = tmp_path / "out"
    run_main(dedupe_db, monkeypatch, "--input", base_with_duplicates, "--output", out)
    p0, p1 = read(out / "part_0000.parquet"), read(out / "part_0001.parquet")
    kept = {(r["INCHIKEY"], r["NAME"]) for r in p0 + p1}
    assert ("KEYCLASSES-A", "Aspirin") in kept and ("KEYCLASSES-A", "CID 123") not in kept
    assert ("KEYNOMIDEN-A", "Caffeine") in kept and ("KEYNOMIDEN-A", "SCHEMBL42") not in kept
    assert ("KEYFORMULE-A", "Mol A") in kept and ("KEYFORMULE-A", "Mol B") in kept       # left as is
    assert ("KEYPREMIER-A", "Premier") in kept and ("KEYPREMIER-A", "Second") not in kept
    adenine = [r for r in p0 if r["INCHIKEY"] == "KEYCLASSEU-A"]
    assert len(adenine) == 1 and adenine[0]["NAME"] == "Adenine"
    assert (adenine[0]["CLASSYFIRE_SUPERCLASS"], adenine[0]["CLASSYFIRE_CLASS"], adenine[0]["CLASSYFIRE_SUBCLASS"]) == CF
    assert not [r for r in p1 if r["INCHIKEY"] == "KEYCLASSEU-A"]                         # "classes only" row removed
    # one key per row, except the group left alone
    keys = [r["INCHIKEY"] for r in p0 + p1]
    assert sorted(k for k in set(keys) if keys.count(k) > 1) == ["KEYFORMULE-A"]
    # file without duplicates: copied byte for byte; original database untouched
    assert (out / "part_0002.parquet").read_bytes() == before["part_0002.parquet"]
    assert {f: (base_with_duplicates / f).read_bytes() for f in os.listdir(base_with_duplicates)} == before
    with open(out / "_dedupe_lignes_retirees.tsv", encoding="utf-8") as h:
        removed = list(csv.DictReader(h, delimiter="\t"))
    criteria = {r["INCHIKEY"]: r["critere"] for r in removed}
    assert criteria["KEYCLASSES-A"] == "a des classes ClassyFire"
    assert criteria["KEYNOMIDEN-A"] == "nom non identifiant"
    assert criteria["KEYPREMIER-A"] == "première dans l'ordre de lecture"
    assert criteria["KEYCLASSEU-A"] == "ligne complète (l'autre n'a que des classes)"


def test_deduplication_row_already_neutral_before_renormalisation(tmp_path, monkeypatch):
    base, old, out = tmp_path / "base", tmp_path / "old", tmp_path / "out"
    base.mkdir()
    old.mkdir()
    # After re-normalisation, both rows have the same key; before, the first one was charged (/p-1)
    write_part(base / "part_0000.parquet", [row("KEYNEUTRE000-A", "Acetate", "C2H4O2", cf=CF),
                                            row("KEYNEUTRE000-A", "Acetic acid", "C2H4O2")])
    write_part(old / "part_0000.parquet", [row("X", "Acetate", inchi="InChI=1S/C2H4O2/c1-2(3)4/h1H3,(H,3,4)/p-1"),
                                           row("X", "Acetic acid", inchi="InChI=1S/C2H4O2/c1-2(3)4/h1H3,(H,3,4)")])
    run_main(dedupe_db, monkeypatch, "--input", base, "--output", out, "--old-dir", old)
    rows = read(out / "part_0000.parquet")
    assert [r["NAME"] for r in rows] == ["Acetic acid"]
    assert rows[0]["CLASSYFIRE_CLASS"] == CF[1]   # classes taken over from the removed row


def test_deduplication_dry_run(base_with_duplicates, tmp_path, monkeypatch):
    out = tmp_path / "out"
    run_main(dedupe_db, monkeypatch, "--input", base_with_duplicates, "--output", out, "--dry-run")
    assert not [f for f in os.listdir(out) if f.endswith(".parquet")]
    assert "Report only" in (out / "_dedupe_journal.txt").read_text(encoding="utf-8")


def test_deduplication_refuses_to_write_over_database(base_with_duplicates, monkeypatch):
    with pytest.raises(SystemExit, match="new folder"):
        run_main(dedupe_db, monkeypatch, "--input", base_with_duplicates, "--output", base_with_duplicates)


# =====================================================================================================
# add_new_molecules.py (dry run: without COCONUT or the NP-Classifier model)
# =====================================================================================================

def test_most_common_value_first_on_tie():
    from collections import Counter
    assert add_new_molecules.most_common_first(Counter(["b", "a", "a"])) == "a"
    assert add_new_molecules.most_common_first(Counter(["b", "a"])) == "b"
    assert add_new_molecules.most_common_first(Counter()) is None


def test_classyfire_taken_from_neighbour_with_different_stereochemistry(tmp_path):
    d = tmp_path / "base"
    d.mkdir()
    write_part(d / "part_0000.parquet", [
        row("AAAAAAAAAAAAAA-BBBBBBBBSA-N", cf=CF),                        # neighbour: same 1st block, same protonation
        row("CCCCCCCCCCCCCC-DDDDDDDDSA-N", cf=CF),                        # two neighbours that disagree
        row("CCCCCCCCCCCCCC-EEEEEEEESA-N", cf=("Lipids", "Fatty Acyls", "x")),
        row("FFFFFFFFFFFFFF-GGGGGGGGSA-M", cf=CF),                        # different protonation (M): not a neighbour
        row("HHHHHHHHHHHHHH-IIIIIIIISA-N", cf=("NOT FOUND", None, None)), # no classes: ignored
    ])
    keys = ["AAAAAAAAAAAAAA-UHFFFAOYSA-N", "CCCCCCCCCCCCCC-UHFFFAOYSA-N", "FFFFFFFFFFFFFF-UHFFFAOYSA-N",
            "HHHHHHHHHHHHHH-UHFFFAOYSA-N"]
    inherited, conflicts = add_new_molecules.classyfire_from_neighbours(str(d), ["part_0000.parquet"], keys)
    assert inherited == {"AAAAAAAAAAAAAA-UHFFFAOYSA-N": (CF, "AAAAAAAAAAAAAA-BBBBBBBBSA-N")}
    assert conflicts == 1


def write_run_csv(path, rows):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    head = ["FILENAME", "NAME", "INCHIKEY", "INCHI", "SMILES", "FORMULA", "EXACTMASS", "AVERAGEMASS"]
    with open(path, "w", newline="", encoding="utf-8") as h:
        w = csv.writer(h, delimiter=";")
        w.writerow(head)
        for r in rows:
            w.writerow([r.get(c, "") for c in head])


def test_new_molecules_dry_run(tmp_path, monkeypatch):
    base, run, out = tmp_path / "base", tmp_path / "run", tmp_path / "out"
    base.mkdir()
    write_part(base / "part_0000.parquet", [row("DEJAPRESENTE-A", "Connue", "CH4"),
                                            row("NOUVELLEMOLECU-BBBBBBBBSA-N", cf=CF)])
    new = {"INCHIKEY": "NOUVELLEMOLECU-UHFFFAOYSA-N", "SMILES": "CCO", "FORMULA": "C2H6O", "INCHI": "InChI=1S/C2H6O"}
    write_run_csv(run / "CSV" / "POS" / "POS_LC.csv", [
        dict(new, FILENAME="a.msp", NAME="Ethanol"),
        dict(new, FILENAME="b.mgf", NAME="Ethanol"),
        dict(new, FILENAME="a.msp", NAME="Alcool"),
        {"FILENAME": "a.msp", "NAME": "Connue", "INCHIKEY": "DEJAPRESENTE-A"},
        {"FILENAME": "a.msp", "NAME": "sans clé", "INCHIKEY": "NOT FOUND"},
    ])
    write_run_csv(run / "CSV" / "NEG" / "NEG_LC.csv", [dict(new, FILENAME="c.json", NAME="Alcool")])
    run_main(add_new_molecules, monkeypatch, "--run", run, "--input", base, "--output", out, "--dry-run")
    with open(out / "_nouvelles_molecules.tsv", encoding="utf-8") as h:
        rows = list(csv.DictReader(h, delimiter="\t"))
    assert len(rows) == 1
    r = rows[0]
    assert r["INCHIKEY"] == "NOUVELLEMOLECU-UHFFFAOYSA-N" and r["spectres"] == "4"
    # "Alcool" twice, "Ethanol" twice: on a tie, the first one met wins (CSV/NEG is read before CSV/POS)
    assert r["NAME"] == "Alcool" and r["autres_noms"] == "1"
    assert r["bibliotheques"] == "NEG_LC|POS_LC" and r["fichiers_entree"] == "a.msp|b.mgf|c.json"
    assert r["classyfire_repris_de"] == "NOUVELLEMOLECU-BBBBBBBBSA-N" and r["CLASSYFIRE_CLASS"] == CF[1]
    assert not [f for f in os.listdir(out) if f.endswith(".parquet")]
    journal = (out / "_journal.txt").read_text(encoding="utf-8")
    assert "spectres dont la molécule est dans la base" in journal


def test_new_molecules_without_coconut_refused(tmp_path, monkeypatch):
    with pytest.raises(SystemExit, match="--coconut"):
        run_main(add_new_molecules, monkeypatch, "--run", tmp_path, "--output", tmp_path / "o")


# =====================================================================================================
# npclassifier_db.py: functions without RDKit
# =====================================================================================================

def test_cell_sorted_or_not_found():
    assert npc.cell(["Terpenoids", "Alkaloids"]) == "Alkaloids|Terpenoids"
    assert npc.cell([]) == "NOT FOUND"


def test_coconut_names_split_by_index():
    known = {"Alkaloids", "Terpenoids", "Carotenoids (C40, β-β)"}
    assert npc.split_names("Alkaloids", known) == ["Alkaloids"]
    assert npc.split_names("Alkaloids|Terpenoids", known) == ["Alkaloids", "Terpenoids"]
    assert npc.split_names("Carotenoids (C40, β-β), Alkaloids", known) == ["Carotenoids (C40, β-β)", "Alkaloids"]
    assert npc.split_names("", known) == []
    assert npc.split_names("Inconnu", known) is None


def test_read_coconut(tmp_path):
    index = {"Pathway": {"Alkaloids": 0, "Terpenoids": 1}, "Superclass": {"Pseudoalkaloids": 0},
             "Class": {"Purine alkaloids": 0}}
    path = tmp_path / "coconut.csv"
    with open(path, "w", newline="", encoding="utf-8") as h:
        w = csv.writer(h)
        w.writerow(["standard_inchi_key", "np_classifier_pathway", "np_classifier_superclass", "np_classifier_class"])
        w.writerow(["KEY1-A", "Terpenoids|Alkaloids", "Pseudoalkaloids", "Purine alkaloids"])
        w.writerow(["KEY2-A", "", "", ""])                       # no pathway: ignored
        w.writerow(["KEY3-A", "Alkaloids", "Classe inconnue", ""])
    coco, unknown = npc.read_coconut(str(path), index)
    assert coco["KEY1-A"] == ("Alkaloids|Terpenoids", "Pseudoalkaloids", "Purine alkaloids")
    assert "KEY2-A" not in coco
    assert coco["KEY3-A"] == ("Alkaloids", "Classe inconnue", "NOT FOUND") and unknown == 1


def test_checkpoint_file_truncated_line_ignored(tmp_path):
    path = tmp_path / "part_0000.parquet.reprise"
    path.write_text("0\tAlkaloids\tA\tB\t.\n1\tTerpenoids\tC\tD\t.\n2\tCoupé", encoding="utf-8")
    assert npc.read_checkpoint(str(path)) == {0: ("Alkaloids", "A", "B"), 1: ("Terpenoids", "C", "D")}
    assert npc.read_checkpoint(str(tmp_path / "absent")) == {}


def test_sparse_fingerprints_rebuilt():
    import numpy as np
    sparse = [(np.array([0, 6143], dtype=np.uint16), np.array([2, 5], dtype=np.int32))]
    x = npc.dense_batch(sparse)
    assert x.shape == (1, 6144) and x[0, 0] == 2 and x[0, 6143] == 5 and x.sum() == 7


def test_rdkit_version_checked(monkeypatch):
    fake = type(sys)("rdkit")
    monkeypatch.setitem(sys.modules, "rdkit", fake)
    fake.__version__ = "2020.03.6"
    assert npc.check_rdkit() == "2020.03.6"
    fake.__version__ = "2022.03.1"   # Morgan fingerprint hashing changed: rejected
    with pytest.raises(SystemExit, match="2022.03"):
        npc.check_rdkit()
