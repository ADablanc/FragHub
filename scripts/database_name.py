# -*- coding: utf-8 -*-
"""
Source database name of an input file, guessed from the file name: used on the command line
(--cli), where the database name is not chosen. Same rules as the INPUT tab of the interface
(GUI/app/utils/database_name.js): an unrecognized name gives "Unknown".
"""
import os
import re

# A word must start at the beginning of the name or after a character that is not a letter ("ALL_GNPS", "MoNA-export"),
# so that "mona" is not recognized in "monacolin". The rules are tried in order: the first one wins.
_START = r"(?:^|[^a-z])"
_END = r"(?:[^a-z]|$)"
RULES = [
    # MSnLib libraries (Zenodo): one file per molecule collection, "20241003_enamdisc_pos_ms2.mgf"
    ("MSnLib", _START + r"(?:msnlib|enamdisc|enammol|mcebio|mcedrug|mcescaf|mcediv|nihnp|otavapep|targetmol)"),
    # MS-DIAL public libraries: "MSMS-Public_experimentspectra-pos-VS19.msp"
    ("MS-DIAL", _START + r"(?:msms-public|msdial|ms-dial)"),
    ("Spectraverse", _START + r"spectraverse"),
    ("MoNA", _START + r"mona" + _END),
    ("GNPS", _START + r"(?:gnps|ccmslib)"),
    ("MassBank", _START + r"(?:massbank|msbnk)"),
    ("HMDB", _START + r"hmdb"),
    ("NIST", _START + r"nist"),
    ("Respect", _START + r"respect" + _END),
]
_COMPILED = [(name, re.compile(pattern)) for name, pattern in RULES]


def guess_database_name(path):
    """Source database guessed from the file name (or full path), "Unknown" if nothing is recognized."""
    name = re.split(r"[/\\]", str(path or ""))[-1].lower()
    for database, pattern in _COMPILED:
        if pattern.search(name):
            return database
    return "Unknown"
