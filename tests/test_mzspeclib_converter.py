# -*- coding: utf-8 -*-
"""Tests of scripts/mzspeclib_converter.py: translation of a FragHub spectrum into mzSpecLib, and writing of the files.

The Rust engine is not used: the spectra are written by hand, like those of the FragHub JSON output.
"""
import json
import os

import pytest
from mzspeclib.backends.json import JSONSpectralLibraryWriter
from mzspeclib.backends.memory import InMemorySpectrumLibrary

import mzspeclib_converter as conv

CAFFEINE = {
    "NAME": "Caffeine", "SPLASH": "splash10-0002-0900000000-1234", "PREDICTED": "false", "MSLEVEL": "2",
    "PRECURSORMZ": "195.0877", "PRECURSORTYPE": "[M+H]+", "IONMODE": "positive", "IONIZATION": "ESI",
    "FRAGMENTATIONMETHODE": "HCD", "COLLISIONENERGY": "20 eV", "RT": "3.25", "COMMENT": "known isomers: 0",
    "FORMULA": "C8H10N4O2", "SMILES": "Cn1cnc2c1c(=O)n(C)c(=O)n2C", "INCHIKEY": "RYYVLZVUVIJVGH-UHFFFAOYSA-N",
    "EXACTMASS": "194.08038", "SPECTRUMID": "CCMSLIB00000001", "NPCLASS_PATHWAY": "Alkaloids",
    "CLASSYFIRE_CLASS": "NOT FOUND", "AVERAGEMASS": "NaN",
    "PEAKS_LIST": [[138.0662, 100.0, "C7H8NO+/1.2"], [110.0713, 45.5]],
}


def payload(d, key=1):
    """Spectrum translated then formatted, read back as a dictionary."""
    text = conv.spectrum_text(conv.to_spectrum(d, key), JSONSpectralLibraryWriter(conv._NullHandle()))
    return json.loads(text)


def attrs(p):
    """{term name: value} of simple attributes; free attributes in the form {"free:FIELD": value}."""
    out, groups = {}, {}
    for a in p["attributes"]:
        if "cv_param_group" in a:
            groups.setdefault(a["cv_param_group"], []).append(a)
        else:
            out[a["name"]] = a.get("value")
    for items in groups.values():
        names = {a["name"]: a for a in items}
        if "other attribute name" in names:
            out["free:" + names["other attribute name"]["value"]] = names["other attribute value"]["value"]
        else:
            main = [a for a in items if a["name"] != "unit"][0]
            unit = [a for a in items if a["name"] == "unit"]
            out[main["name"]] = (main["value"], unit[0]["value"] if unit else None)
    return out


def analyte_attrs(p):
    return {a["name"]: a.get("value") for a in p["analytes"]["1"]["attributes"] if "cv_param_group" not in a}


# --- Small functions ---

@pytest.mark.parametrize("adduct, charge", [
    ("[M+H]+", 1), ("[M-H]-", -1), ("[M+2H]2+", 2), ("[M-2H]2-", -2), ("[M]+*", 1), ("[M+Na]", None), ("", None),
])
def test_charge_read_at_end_of_adduct(adduct, charge):
    assert conv.adduct_charge(adduct) == charge


def test_empty_values_not_written():
    d = {"a": "", "b": "  NOT FOUND ", "c": "NaN", "d": None, "e": " 12 ", "f": 3.5}
    assert [conv._value(d, k) for k in "abcdef"] == [None, None, None, None, "12", "3.5"]
    assert conv._value(d, "absent") is None


def test_de_novo_formula_as_mzpaf_annotation():
    assert str(conv.denovo_annotation("C7H8NO+/1.23")[0]) == "f{C7H8NO}/1.23ppm"
    assert str(conv.denovo_annotation("C7H4NO3-/-0.5")[0]) == "f{C7H4NO3}/-0.5ppm"
    assert conv.denovo_annotation("pas une formule") == []
    assert conv.denovo_annotation("") == []


# --- Translation of a complete spectrum ---

def test_complete_spectrum_translated_into_psi_ms_terms():
    p = payload(CAFFEINE)
    a = attrs(p)
    assert a["library spectrum name"] == "Caffeine"
    assert a["splash key"] == "splash10-0002-0900000000-1234"
    assert a["spectrum origin type"] == "observed spectrum"
    assert a["ms level"] == 2
    assert a["experimental precursor monoisotopic m/z"] == (195.0877, "m/z")
    assert a["scan polarity"] == "positive scan"
    assert a["ionization type"] == "electrospray ionization"
    assert a["dissociation method"] == "beam-type collision-induced dissociation"
    assert a["collision energy"] == (20.0, "electronvolt")
    assert a["retention time"] == (3.25, "minute")
    assert a["library spectrum comment"] == "known isomers: 0"
    assert a["number of peaks"] == 2
    # Fields without a suitable term: free attributes that keep the FragHub name
    assert a["free:SPECTRUMID"] == "CCMSLIB00000001"
    assert a["free:NPCLASS_PATHWAY"] == "Alkaloids"
    # Empty and "NOT FOUND" values left out
    assert "free:CLASSYFIRE_CLASS" not in a
    an = analyte_attrs(p)
    assert an["molecular formula"] == "C8H10N4O2"
    assert an["InChIKey"] == "RYYVLZVUVIJVGH-UHFFFAOYSA-N"
    assert an["adduct ion formula"] == "[M+H]+"
    assert an["charge state"] == 1
    # Peaks: m/z, intensities, and de novo formula as annotation
    assert p["mzs"] == [138.0662, 110.0713] and p["intensities"] == [100.0, 45.5]
    assert p["peak_annotations"] == ["f{C7H8NO}/1.2ppm", "?"]


@pytest.mark.parametrize("energy, expected", [
    ("20 eV", ("collision energy", (20.0, "electronvolt"))),
    ("35 NCE", ("normalized collision energy", (35.0, "percent"))),
    ("Ramp 10/40 eV", ("collision energy ramp start", (10.0, "electronvolt"))),
    ("Ramp 20/60 NCE", ("percent collision energy ramp end", (60.0, "percent"))),
    ("40 V", ("free:COLLISIONENERGY", "40 V")),       # unit rejected by the vocabulary: kept as is
    ("10, 20, 40 eV", ("free:COLLISIONENERGY", "10, 20, 40 eV")),
])
def test_collision_energies(energy, expected):
    a = attrs(payload({"COLLISIONENERGY": energy, "PEAKS_LIST": []}))
    assert a[expected[0]] == expected[1]


def test_unknown_values_kept_as_free_attributes():
    a = attrs(payload({"PREDICTED": "peut-être", "MSLEVEL": "2-3", "IONMODE": "both", "IONIZATION": "DESI",
                       "FRAGMENTATIONMETHODE": "SID", "PRECURSORMZ": "abc", "RT": "n/d", "PEAKS_LIST": []}))
    assert a["free:PREDICTED"] == "peut-être"
    assert a["free:MSLEVEL"] == "2-3"
    assert a["free:IONMODE"] == "both"
    assert a["free:IONIZATION"] == "DESI"
    assert a["free:FRAGMENTATIONMETHODE"] == "SID"
    assert a["free:PRECURSORMZ"] == "abc"
    assert a["free:RT"] == "n/d"


def test_predicted_spectrum():
    assert attrs(payload({"PREDICTED": "true", "PEAKS_LIST": []}))["spectrum origin type"] == "predicted spectrum"


def test_free_value_with_vertical_bar_kept_whole():
    # mzspeclib used to split "Polyketides|Terpenoids" (NPClassifier) into accession + value
    a = attrs(payload({"NPCLASS_PATHWAY": "Polyketides|Terpenoids", "PEAKS_LIST": []}))
    assert a["free:NPCLASS_PATHWAY"] == "Polyketides|Terpenoids"


def test_term_accession_not_glued_back():
    p = payload({"IONMODE": "negative", "PEAKS_LIST": []})
    polarity = [x for x in p["attributes"] if x["name"] == "scan polarity"][0]
    assert polarity["value"] == "negative scan" and polarity["value_accession"] == "MS:1000129"


# --- Writing the files ---

def spectra(n, start=0):
    return [json.dumps({"NAME": f"Mol{i}", "PRECURSORMZ": "100.5", "IONMODE": "negative",
                        "PEAKS_LIST": [[50.0 + i, 100.0]]}) for i in range(start, start + n)]


@pytest.fixture
def sink(monkeypatch):
    """Sink without parallel processes (conversion in the test process)."""
    s = conv.MzSpecLibSink(workers=1)
    monkeypatch.setattr(s, "_ensure_pool", lambda: setattr(s, "pool", False) or conv._worker_init())
    yield s
    s.close()


def reference_text(texts, name="POS_LC", version="2.0.0"):
    """What mzspeclib would write for the whole library at once (same header, same formatting)."""
    library = InMemorySpectrumLibrary(create_index=False)
    library.add_attribute("MS:1003186|library format version", "1.0")
    library.add_attribute("MS:1003188|library name", name)
    library.add_attribute("MS:1003189|library description", f"Spectral library built by FragHub {version}")
    writer = JSONSpectralLibraryWriter(conv._NullHandle())
    writer.write_header(library)
    for key, text in enumerate(texts, 1):
        writer.write_spectrum(conv.to_spectrum(json.loads(text), key))
    return json.dumps(writer.buffer, indent=2, sort_keys=True)


def test_file_identical_to_mzspeclib_one(tmp_path, sink):
    path = str(tmp_path / "MZ" / "POS_LC.mzSpecLib.json")
    texts = spectra(7)
    sink.begin(path, "POS_LC", version="2.0.0")
    sink.add(texts[:3])   # several batches
    sink.add(texts[3:])
    sink.end()
    assert open(path, encoding="ascii").read() == reference_text(texts)
    assert sorted(os.listdir(tmp_path / "MZ")) == ["POS_LC.mzSpecLib.json"]   # neither .part nor .tmp


def test_library_without_spectrum(tmp_path, sink):
    path = str(tmp_path / "NEG_GC.mzSpecLib.json")
    sink.begin(path, "NEG_GC", version="2.0.0")
    sink.end()
    data = json.load(open(path, encoding="ascii"))
    assert data["spectra"] == [] and data["attributes"][1]["value"] == "NEG_GC"


def test_update_appends_with_following_keys(tmp_path, sink):
    path = str(tmp_path / "POS_LC.mzSpecLib.json")
    sink.begin(path, "POS_LC", version="2.0.0")
    sink.add(spectra(3))
    sink.end()
    sink.begin(path, "POS_LC", update=True, version="2.0.0")
    sink.add(spectra(2, start=3))
    sink.end()
    # same result as the 5 spectra written at once
    assert open(path, encoding="ascii").read() == reference_text(spectra(5))


def test_update_without_new_spectrum_file_unchanged(tmp_path, sink):
    path = str(tmp_path / "POS_LC.mzSpecLib.json")
    sink.begin(path, "POS_LC", version="2.0.0")
    sink.add(spectra(2))
    sink.end()
    before = open(path, "rb").read()
    sink.begin(path, "POS_LC", update=True, version="2.0.0")
    sink.end()
    assert open(path, "rb").read() == before


def test_faulty_spectrum_ignored_others_written(tmp_path, sink, capsys):
    path = str(tmp_path / "POS_LC.mzSpecLib.json")
    texts = spectra(3)
    texts[1] = json.dumps({"NAME": "cassé", "PEAKS_LIST": [["pas un nombre", 1]]})
    sink.begin(path, "POS_LC", version="2.0.0")
    sink.add(texts)
    sink.end()
    data = json.load(open(path, encoding="ascii"))
    names = [a["value"] for s in data["spectra"] for a in s["attributes"] if a["name"] == "library spectrum name"]
    assert names == ["Mol0", "Mol2"]
    assert "1 spectrum(s) skipped" in capsys.readouterr().out


def test_stop_leaves_nothing_and_keeps_old_file(tmp_path, sink):
    path = str(tmp_path / "POS_LC.mzSpecLib.json")
    sink.begin(path, "POS_LC", version="2.0.0")
    sink.add(spectra(2))
    sink.end()
    before = open(path, "rb").read()
    sink.begin(path, "POS_LC", version="2.0.0")
    sink.add(spectra(5))
    sink.abort()
    assert open(path, "rb").read() == before
    assert sorted(os.listdir(tmp_path)) == ["POS_LC.mzSpecLib.json"]


def test_parallel_conversion_same_result(tmp_path):
    """With real conversion processes: same file as in a single pass."""
    path = str(tmp_path / "POS_LC.mzSpecLib.json")
    texts = spectra(30)
    s = conv.MzSpecLibSink(workers=2)
    try:
        s.begin(path, "POS_LC", version="2.0.0")
        for i in range(0, 30, 4):
            s.add(texts[i:i + 4])
        s.end()
    finally:
        s.close()
    assert open(path, encoding="ascii").read() == reference_text(texts)
