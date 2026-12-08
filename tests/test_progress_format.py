# -*- coding: utf-8 -*-
"""Tests of the command-line progress bar texts (scripts/progress_format.py) and of the database name
guessed from the file name (scripts/database_name.py), same rules as the interface."""
import pytest

import database_name
import progress_format as pf


def test_sizes_in_mb_then_gb():
    assert pf.size_unit(999_999_999) == "MB" and pf.size_unit(1_000_000_000) == "GB"
    assert pf.format_size(350_200_000) == "350.2 MB"
    assert pf.format_size(1_420_000_000) == "1.42 GB"
    assert pf.format_size(2_048_000_000, "MB") == "2,048.0 MB"
    assert pf.format_rate(1_350_000_000) == "1.35 GB/s"


def test_reading_in_bytes():
    assert pf.progress_texts(350_200_000, 800_000_000, "bytes", 2) == ("350.2 of 800.0 MB", "175.1 MB/s")
    assert pf.progress_texts(350_200_000, 2_048_000_000, "bytes", 2)[0] == "0.35 of 2.05 GB"
    assert pf.progress_texts(0, 10, "bytes", 0) == ("0.0 of 0.0 MB", "0.0 MB/s")


def test_writing_spectra_and_bytes():
    assert pf.progress_texts(1200, 5000, "spectra", 4, 1_420_000_000) == \
        ("1200 of 5000 spectra | 1.42 GB written", "355.0 MB/s")


def test_other_steps_in_items():
    assert pf.progress_texts(30, 300, "rows", 2) == ("30 of 300 rows", "15.0 rows/s")


@pytest.mark.parametrize("filename, database", [
    ("20241003_enamdisc_neg_ms2.mgf", "MSnLib"),
    ("20250828_targetmol_hts_np_pos_ms2.mgf", "MSnLib"),
    ("ALL_GNPS.json", "GNPS"),
    ("CCMSLIB00000001547.mgf", "GNPS"),
    ("MassBank_RIKENformat.msp", "MassBank"),
    ("MoNA-export-Experimental_Spectra.msp", "MoNA"),
    ("MSMS-Public_experimentspectra-pos-VS19.msp", "MS-DIAL"),
    ("spectraverse-1.0.2.mgf", "Spectraverse"),
    ("nist23_hr_msms.msp", "NIST"),
    (r"C:\GNPS\data\MoNA.msp", "MoNA"),              # only the file name counts
    ("/home/axel/MoNA/mes_spectres.mgf", "Unknown"),
    ("monacolin_standards.mgf", "Unknown"),          # "mona" inside another word
    ("irrespective.msp", "Unknown"),
    ("", "Unknown"),
    (None, "Unknown"),
])
def test_guessed_database_name(filename, database):
    assert database_name.guess_database_name(filename) == database
