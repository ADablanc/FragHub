# Input set of the end-to-end test

Used by `tests/test_end_to_end.py`: the whole of FragHub runs on the `input/` folder, and each output file
is compared byte for byte with `reference/` (output of a validated run, with the internal database version given in
`reference/_database_version.txt`).

## `input/`

- `examples/`: a few spectra from each source file, taken at regular intervals (5 per file), plus one
  in silico spectrum per source when there is one. Every source and every format read by FragHub is there:
  MoNA (MSP and JSON), GNPS (JSON, MGF, MSP), MassBank (MSP in NIST and RIKEN formats), MSMS-Public (MS-DIAL),
  MetaboAnalyst (CSV, experimental and predicted), MSnLib (MGF, JSON, JSONL), Spectraverse (MGF).
  One spectrum per file; the name of the original file is kept before `__exN`.
- `random/`: 10 spectra drawn at random from each original file (tool `scripts/build_dataset`, seed 42),
  copied byte for byte; `_sample_info.txt` says where they come from (ignored by FragHub).
- `MoNA-export-Experimental_Spectra__acyl_coa.msp`: the four MoNA Acyl-CoA whose InChI was lost on reading
  (`"inchi=1"` flag in the Comments; MoNA022203, MoNA022204, MoNA022998, MoNA023010).

The spectra come from public libraries; each keeps the licence of its source (MoNA, GNPS, MassBank,
MSMS-Public / RIKEN, MetaboAnalyst, MSnLib, Spectraverse), given in the spectrum when the source provides it. They are
used only for the tests.

The files of `tests/data/` are never converted by git (`.gitattributes`: `-text`): the size of an input
file is part of its fingerprint (FILEHASH), and a line-ending conversion would change the output.

## Changing the input set or the reference

After an intended change to an output, or a new version of the database:

```
python -m pytest tests/test_end_to_end.py --update-reference
git diff --stat tests/data/end_to_end/reference
```

Check the differences, then commit the new reference together with the change that explains it.
