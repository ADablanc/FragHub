# FragHub 2.0.0: detailed changes

What changed in version 2.0.0, and why, in full. The [CHANGELOG](../CHANGELOG.md) gives the short version.

## RDKit C++

Molecule derivation and exact masses are computed by RDKit C++ called directly from Rust, on all cores; RDKit Python is no longer used nor bundled.

## License

FragHub is now distributed under the CeCILL 2.1 license (`LICENSE`), replacing CC BY-NC 4.0.

## Input files

- Extensions are recognized in upper or lower case (`.MSP` files were found but silently not read).
- `.jsonl` files are read, and MSP files with several peaks per line (NIST format, `85 999; 86 23;`) keep all their peaks (only the first peak of each line was read).

Metadata reading:

- `FILENAME` is the original database file name when the spectrum gives one (`FILENAME=` in MSnLib or GNPS MGF, GNPS JSON `source_file`), otherwise the input file name, and the rules that recognize a file by its name (GC `_GC` suffix, in silico libraries) always use the input file name (before, a `FILENAME` field in the spectrum silently replaced it for these rules too).
- An empty or `N/A` field no longer hides a filled field of the same meaning (GNPS JSON `INCHI_AUX` = `N/A` now gives way to `InChIKey_smiles`).
- MoNA JSON values recomputed by MoNA (`computed`) are used only when the original value is missing (the submitter's SMILES was replaced by MoNA's, without stereochemistry).
- New field names read: `ionization`, `ion source`, `dissociation method`, `fragmentation_method`, `InChIKey_smiles` / `InChIKey_inchi`, `Formula_smiles` / `Formula_inchi`, Spectraverse `COLLISION_ENERGY_1/2/3` (joined; fields 1 and 2 are a ramp and fields 1, 2 and 3 are steps, as described in the Spectraverse article, written `Ramp` / `Stepped`; the `eV` unit given by the article is added only for Spectraverse spectra, recognized by their `SPECTRAVERSE…` identifier and their normalized collision energy fields).
- JSON lists of values are read as text (MSnLib merged spectra: `collision_energy` = `[20.0, 30.0, 60.0, 40.0]` was ignored).
- An empty adduct is read from the end of the name when it is written there and is a known adduct (GNPS MGF: `Hectochlorin M+Na`), and removed from the name.
- MoNA MSP `computed` values are used as a fallback too, like in JSON.
- Library identifiers are read when `SPECTRUMID` is missing or only a number (Spectraverse `TITLE`, MSnLib 2025 `USI`).
- Collision energy and InChIKey written at the end of the name are removed (MS-DIAL: `Piperine; CE0; MXXW…`).
- Two fields written on one MSP line are split (GNPS MSP `RETENTIONTIME: CCS: …`), only when the second colon is followed by a space (MassBank RIKEN `LINKS: INCHIKEY:…; CAS:…` is kept whole).
- Peaks separated by blank lines are kept with their spectrum (MSP: a block made only of peak lines belongs to the previous spectrum, e.g. MoNA; MGF: blank lines are ignored), they were lost or read as separate spectra.
- An empty MGF field (`KEY=`) no longer takes the next line as its value.
- Quotes around a SMILES, InChI or InChIKey are removed (a quoted InChI was taken for a SMILES and replaced the real one).
- Unusable peaks (zero or negative intensity or m/z) are removed when the file is read, before the SPLASH is computed, so that the same spectrum gets the same SPLASH whatever the format (GNPS JSON keeps zero-intensity peaks that its MSP and MGF exports leave out) and is recognized as a duplicate.
- Quotes around JSON values are removed, as in MSP.
- The instrument is also searched in the ionization / ion source fields and in other fields that describe it (MoNA `mass analyzer`, `chromatography type`, `sample introduction`; GNPS JSON `Ion_Source`), so that GNPS JSON gives `LC-ESI-FT` like its MSP export instead of `LC-FT`.
- A collision energy written in the name is kept in `COLLISIONENERGY` when that field is empty, for every format (GNPS, MS-DIAL `CE30`).
- MoNA JSON spectra without the `In-Silico` tag go through the same in silico detection as the other formats (they were always marked experimental, even with an `in-silico QTOF` instrument type).
- MoNA `origin`, tags and library, and library identifiers (MoNA MSP `LipidBlast2022_006705`) are used to recognize in silico spectra, with a version number allowed after a tool name.
- A MSP precursor m/z equal to a value computed by MoNA (`computed [2M-H]-=…`) is used only when the measured one (`pepmass`) is missing.
- The original ionization (`LC-ESI`) is kept for the instrument search, which only saw the normalized one (`ESI`) and lost the LC (GNPS JSON gave `ESI-FT`, its MSP `LC-ESI-FT`).
- Spaces around MoNA JSON field names are removed, as in MSP (`analytical method     ` was not read), and MoNA `analytical method` (`Theoretical in-silico spectrum (QCEIMS)`) is used to recognize in silico spectra, as are the other names of a MoNA JSON compound (`$:07 In-Silico-Spectrum`, written as `Synon:` lines in MoNA MSP).
- In MoNA MSP, the original exact mass of the Comments (`exact mass=`) is used before the `ExactMass:` line, computed by MoNA.
- Decimal numbers of the comments are ignored when the instrument is searched there (computed masses such as `365.5269` gave `AB SCIEX 365`, `LC-QQQ` to spectra without any instrument information), and a comment made of `"key=value"` fields (MoNA MSP), already read field by field, is no longer searched for the instrument (single letters gave `B`, `FD` or `CE`).
- A SMILES, InChI or InChIKey found in the wrong field is moved only when it really has the expected form (checked SMILES atoms, complete InChI, InChIKey) and when the right field is empty, so it never overwrites a value of the file.
- The adduct written at the end of a name emptied as a placeholder (GNPS MGF `0 [M-H]-`) is still read, and an adduct written after a structure (`InChI=1S/… [M-H]-`) is removed from it and used when no adduct is found elsewhere (an adduct written in full between brackets, such as `[M]-`, is accepted there even when it is not in the adduct tables, as in the adduct field).
- GNPS "suspect" spectra (`Suspect related to …`, structure followed by a mass offset such as `- 14.016 Da`), whose structure is that of a related compound and not of the measured molecule, are deleted (`suspect_related_structure.csv`, counted with the spectra without usable structure) (a damaged MoNA InChIKey `ZZORFUFYDOWNEF-UHFFFAOYAR` replaced the SMILES), and a value shaped like an InChIKey is preferred to one that is not (GNPS JSON `INCHI_AUX`, an InChI followed by the adduct, removed about 350 spectra that have a structure).
- ClassyFire and NPClassifier classes taken from the internal database are written without the double quotes that the categorical columns added (`"Alkaloids"`, `"NOT FOUND"`).
- Spectra without peaks are no longer dropped silently while reading: they are written to `DELETED_SPECTRUMS` with the reason `peaks list is empty`.
- New MoNA field names read: `MSn observed RT` (retention time), `ionization method`, `fragmentation mode` / `fragmentation method` / `collisiontype` (fragmentation method), `mstype` (MS level), `monoisotopic mass`, `spectrum analyzer type` (used for the instrument search).
- The ionization written in the ion mode field (MoNA `ionization mode: ESI`) is read when no other field gives it.
- A MoNA JSON comment written as a list of `"key=value"` fields (`"retention time=2.2957"`) is read field by field, as in MSP, and used only when no real field gives the value.

## Collision energy

Read when written at the end of the name with its unit (GNPS / Metaboanalyst `TYRAMINE - 20.0 eV`, `… 20eV M-H`, `Asperterrol(10-30V+20V)`, `… 40 NCE`; the energy is removed from the name, an adduct after it is kept), as an MS-DIAL name piece with a space or a unit (`CE 20V`, `30eV`, also in the middle of the name; `CE0` is kept as written, `CE0`, since `0` alone means an empty value), and in the comment when the field is empty (MassBank `averaging of repeated ion fragments at 30.0 NCE`, `CollisionEnergy:102040`, `CE:Ramp 5-60 V`, `collisionenergy=90`), never for GC / EI spectra (70 eV is the ionization energy); new MoNA field names read: `collision energy voltage`, `collision energy level`, `stepped nce`, `hcd`, `collision energies`; a collision energy with a number wins over a level written in words (`high`).

## Collision energy written the same way everywhere

, without any unit conversion: the unit is kept (`eV`, `V`), percentages, `NCE` and `(nominal)` are written `NCE` (`75 % (nominal)` -> `75 NCE`), useless decimals are removed (`20.0eV` -> `20 eV`), several energies are separated by `/` and preceded by `Ramp` or `Stepped` only when the source says so or the writing makes it clear (`Ramp 5-60 V` -> `Ramp 5/60 V`, `20-40eV` -> `Ramp 20/40 eV`, `HCD (NCE 20-30-40%)` -> `Stepped 20/30/40 NCE`), otherwise as a plain list (`[20.0, 30.0, 60.0]` -> `20/30/60`, GNPS `102040` -> `10/20/40`); a fragmentation method written with the energy (`35 CID`, `65HCD`) goes to `FRAGMENTATIONMETHODE` when that field is empty; an analyzer written after the energy (`35 eV FT-MS`, `35 eV IT-MS`) is removed from it and written in `INSTRUMENTTYPE` only when that field is empty (never overwritten); other writings (`CE0`, `low`, `3 kV`, `15, 30, 45, 60, 70 or 90 (nominal)`...) are kept as they are; `CE75` -> `75`, `NCE_20_30_40` -> `20/30/40 NCE`.

## Lower memory use, same results

The peaks are no longer kept twice (a text copy of every peak list was stored next to the peaks, used only by some deletion files: it is now written from the peaks when needed); the spectra deleted during cleaning are written to `DELETED_SPECTRUMS` and freed batch by batch instead of being kept until the end of the step; the MSP text is produced while writing instead of being prepared for all spectra in advance (the "Converting CSV to MSP" step disappears); the mass & adduct correction and the splitting into output files move the spectra instead of copying them; unused reserved memory is released after reading the files and after cleaning; the raw text of the MSP and MGF files is freed batch by batch while it is read. On the full test set (35 files, 9.3 GB), the memory peak drops from 29.9 GB to 20.2 GB (-33 %), with byte-identical outputs and the same run time; reading GNPS MSP alone needs 22 % less memory.

## Stop button and Ctrl+C stop a run within about a second, safely

A stop flag shared by all threads is checked in every long loop (reading, cleaning, RDKit, correction, duplicates, writing...), instead of only between steps; Ctrl+C is caught by the Rust engine in the command line (a second Ctrl+C quits immediately). When a run stops or fails, the output directory is put back exactly as it was before the run: files created by the run are removed, completed files are cut back to their previous content, replaced files and the previous outputs set aside by `reset_updates` are restored (they were deleted at the start of the run before).

## De novo formulas of negative spectra written with `-`

(`C7H4NO3-/1.23`): the ion is deprotonated (one H removed), but `+` was always written.

## GC spectra without ion mode

Are still set to positive (electron ionization), except in negative chemical ionization (NCI, ECNI...), where nothing is guessed.

## mzSpecLib output rewritten

The spectra are sent by the Rust engine, in batches, straight to the `mzspeclib` library (no more reading back of the MSP files, so `--msp no` no longer prevents the mzSpecLib output), converted in parallel. Every FragHub field is written separately with its PSI-MS term (adduct, charge read from the adduct, ms level, dissociation method, ionization type, scan polarity, collision energy in eV or normalized collision energy in %, ramps, retention time in minutes, origin observed / predicted, splash key, masses...) or, when the vocabulary has no suitable term, as a named free attribute (`SPECTRUMID`, `FILENAME`, `INSTRUMENT`...); empty and `NOT FOUND` values are no longer written; each file starts with a library header (format version, name). Before, the generic MSP reader of `mzspeclib` lost most fields, wrote every collision energy in eV (`35 V` became 35 eV) and dropped spectra with a text retention time or an unknown ion mode. Checked with the `mzspeclib` validator.

## Fragmentation method

Read when it is written elsewhere and `FRAGMENTATIONMETHODE` is empty: an isolated upper-case abbreviation (HCD, CID, EAD, UVPD, ETD...) in the instrument or its type (GNPS `HCD; Lumos`, `LC-ESI-CID`), in the origin or the library (MS-DIAL `origin=HCD natural product library`, MoNA `UVPD on Thermo IQX`), `in source CID` -> `in-source CID`, and a method stuck to an energy in a GNPS name (`Catechin_HCD40_170906`: HCD, and 40 as energy if empty); the origin written in the comment is read too (MS-DIAL `origin=…`, MoNA MSP `"origin=uvpd.msp"`); never a PubChem identifier (`CID 638`); when two different methods are written, only the one that begins a library or file name is taken, if it is the only one (`HCD natural product library, acquired in adjunct with UVPD library` -> HCD); methods written in lower case are written in upper case (`cid` -> `CID`), other method writings are kept (`LOW-ENERGY CID`), and a value that is not a method is removed (MoNA NIST-Glycan `IT/ion trap`, an analyzer).

## Duplicates

The duplicate kept (same SPLASH and InChIKey) gets the values of the removed duplicates for its empty fields (retention time, collision energy, instrument...); no value of the kept spectrum is replaced, and its file, database, identifiers, comment and in silico status stay its own. Before, the information of the removed duplicates was lost (Metaboanalyst NEG: 283 retention times and 61 collision energies out of 2,744 duplicates).

## Molecule normalization

InChI and InChIKey are computed on the desalted, neutralized molecule, before the tautomer step (standard identifiers, stereochemistry no longer lost); output SMILES are normalized with the RDKit canonical tautomer (stereochemistry kept), unless it changes the InChI; salts written as InChI are now desalted too. The internal database is re-normalized the same way (`fraghub_rust.renormalize_internal_database`); very big molecules (more than 100 heavy atoms, `FRAGHUB_RENORM_BIG_ATOMS`) are computed last, so that a few molecules taking hours no longer hold up the rest of the database. The shipped internal database (`datas/internal_databases.parquet`) is now the re-normalized one (66,664 InChIKey and 1,858,839 SMILES changed out of 7.17 million molecules); 37 synthetic molecules whose canonical tautomer RDKit cannot compute in reasonable time (giant aromatic systems: nanographenes, porphyrin arrays, foldamers, macrocycles, 100 to 247 heavy atoms), none of them in COCONUT or LOTUS, are removed from it (list in `_molecules_trop_longues.tsv` of the re-normalization output). Re-normalization diagnostic mode (`FRAGHUB_RENORM_MAX_SECS`): the main thread also notes the molecules that RDKit never gives back (its time limit is only checked between two tautomer transformations) and the program ends without waiting for them; `FRAGHUB_RENORM_DROP_TOO_LONG=1` removes the noted molecules from the output instead of leaving their files unwritten.

## NPClassifier classes of the internal database recomputed

(`scripts/build_dataset/npclassifier_db.py`): the NP-Classifier V1 models were trained with the Morgan fingerprints of RDKit 2020, whose hashing changed in RDKit 2022.03; the classes computed with a recent RDKit were wrong outside COCONUT (`Alkaloids / NOT FOUND / NOT FOUND` for most molecules). Each molecule now takes the COCONUT classes when its full InChIKey is in COCONUT, otherwise the classes of the model run with RDKit 2020.03.6 in a dedicated environment (rewrite of the official code, checked against COCONUT: same pathway 95.6 %, same three levels 89.5 %); rows without a readable SMILES keep their classes. On 7 649 795 rows: pathway changed for 3 821 924, superclass for 3 573 583, class for 2 645 710; `NOT FOUND` superclasses 5 382 619 -> 4 101 037, classes 6 462 708 -> 4 592 205. Multiple values of a cell are sorted alphabetically. No other column changes (ClassyFire, InChIKey, SMILES, masses).

## Internal database: duplicates removed, new molecules added

The database now has one row per InChIKey (`scripts/build_dataset/dedupe_db.py`): the re-normalization had given the same InChIKey to a molecule and to its charged forms, and FragHub kept the last row read; the row kept is the one that was neutral before the re-normalization, then the one with ClassyFire classes, then the one with a real name (26 417 rows removed, ClassyFire classes taken from a removed row for 112 molecules; 154 groups whose rows have different formulas are left as they are). The 325 112 molecules of the spectral libraries that were not in the database are added in a new file `part_0016.parquet` (`scripts/build_dataset/add_new_molecules.py`), with the identifiers and masses computed by FragHub, the NPClassifier classes (COCONUT when the full InChIKey is there, otherwise the model run with RDKit 2020.03.6) and, when a molecule of the database differs only by its stereochemistry and all such molecules agree, its ClassyFire classes (4 683 molecules); the other ClassyFire classes are left empty. Most of these new molecules are synthetic compounds (screening libraries, combinatorial syntheses): their NPClassifier classes are those given by the model and have no biosynthetic meaning.

## Internal database moved out of the git repository

The database (17 parquet files, 1.1 GB) is published on Zenodo ([10.5281/zenodo.24171531](https://doi.org/10.5281/zenodo.24171531)) and is no longer tracked by git. `datas/internal_database.json` gives the version to use (address, size and SHA-256 of the archive, list of its files). When `datas/internal_databases.parquet` holds no parquet file, FragHub downloads the archive before loading the database (`scripts/internal_database.py`: download resumed after an interruption, size and SHA-256 checked, files unzipped in a temporary folder renamed at the end); `build_backend.py` and `build_all.py` do the same before compiling, so the installers still bundle the database. In the interface, the start screen shows the progress of the download (`Downloading molecule database… 42 % of 1.1 GB`): the back-end downloads in a separate thread and gives its state at `/database-status`. A database already on disk is never replaced, even when it differs from the reference. `scripts/build_dataset/make_archive.py` builds the archive and the reference file of a new version.

## Instrument tree regenerated

(`datas/instruments_tree.json`, built from `Instrument_tree.xlsx` by the new Rust tool of the `instrument_decision_tree` branch, which replaces the pandas script): the keys are written like the text FragHub searches, so 11 models that could never be found are now recognized (TripleTOF `6600`/`5600`, `5500+`, `6500+`, `PTR-TOF …`, `JMS-HX/HX 110A`); with a known model, LC/GC is also completed when the ionization is known (`ESI-FT` -> `LC-ESI-FT`; micrOTOF-Q: ESI -> LC, APCI -> GC), so GC spectra written `CI-B` are now recognized as GC; models are sorted by length over the whole tree (without a brand, `Esquire 3000` was taken for the AB SCIEX `3000`); where the spreadsheet gives both HIGH and LOW, the resolution is the majority of its instruments when the analyzer is known (QTOF -> HIGH, QQQ / QQ / QIT -> LOW) and is no longer completed without an analyzer (`ESI`, `GC`, `EI` or a brand alone got HIGH); unused branches removed (10 277 -> 5 090 solutions).

## MALDI, FAB and FD spectra are direct injection

Nine instruments of the instrument tree were written as LC in `Instrument_tree.xlsx` although their source takes the sample from a plate, a probe or an emitter, without chromatography: MALDI (Shimadzu Axima, Bruker FLEX, JEOL JMS-S3000), FAB (JEOL JMS DX-300, DX-303, JMS-700, JMS-HX 110, JMS-HX/HX 110A) and FD (JEOL JMS DX-300). `MALDI-TOF` became `LC-MALDI-TOF` and `FAB-EBEB` became `LC-FAB-EBEB`; they are now DI (12 476 solutions). Without a recognized model, a type with MALDI, FAB or FD and no LC / GC / CE / DI also gets DI (`MALDI-TOF` -> `DI-MALDI-TOF`, `FAB-EBEB` -> `DI-FAB-EBEB`, `FD-B` -> `DI-FD-B`), like ESI gives LC and EI gives GC: these spectra go to the DI libraries. A type written with LC in the file is kept (continuous-flow FAB coupled to an LC existed). The DI of the tree now completes a type the same way as its LC or GC, and the `TOFTOF` analyzer is no longer erased by the tree (`MALDI-TOFTOF` became `MALDI`).

## Instrument search when several brands are cited

(pump, column or chromatograph of another brand): the brand whose model is found wins, otherwise the one that recognizes the most levels (LC/GC, analyzer, ionization); before, the first brand of the tree always won and the instrument stayed unknown (`LC-10ADVPmicro HPLC, Shimadzu; LTQ Orbitrap, Thermo Scientific` -> Shimadzu; now Thermo LTQ Orbitrap, high resolution). Unchanged when a single brand is cited.

## LC/GC completed in the instrument type

When the type kept has no LC, GC or CE, the ionization decides (ESI -> LC, it is never done in GC; EI -> GC), otherwise the LC/GC of the recognized model (`ESI-QTOF` -> `LC-ESI-QTOF`, `EI-B` -> `GC-EI-B`, `APCI-ITFT` of a known model -> `LC-APCI-ITFT`). Before, the type of the file was kept without its separation when the tree proposed a less precise type (`ESI-QTOF` of a TripleTOF 5600, typed `TOF` in the spreadsheet).

## Direct injection (DI) libraries

Spectra acquired without chromatography (word `DI` in the type or the ionization, `Flow-injection`, `direct infusion`, `FIA` in the instrument fields, or an explicit sentence in the comment such as MassBank's `The sample was injected by direct infusion.`) get `DI` instead of `LC` in their type (`DI-ESI-QTOF`) and have their own branch in the report. In the output files (CSV, MSP, JSON and mzSpecLib), they are written in the LC files (`POS_LC`, `NEG_LC` and their in silico versions), after the LC spectra: there is no DI file. PTR instruments are DI in the instrument tree. Apart from the output files, DI spectra follow the LC rules (adduct required).

## `QQ` searched as `QQQ` in the instrument tree

(MassBank writes triple quadrupoles `QQ`, the tree `QQQ`): the resolution of these spectra is found again; the type written in the file is not changed.

## Instrument tree regenerated from the corrected spreadsheet

TripleTOF -> QTOF; Q Exactive, Exploris -> QFT; Exactive -> FT; LTQ -> IT; triple quadrupoles written `QQQ` everywhere; ZQ -> Q, ESI, LOW; TSQ ionization ESI (not EI); unit-resolution analyzers (triple quadrupoles, ion traps) LOW; chromatographs removed (Waters 2690, Thermo Trace 1310); typos; multi-word models recognized in any word order (`TripleTOF 6600` and `6600 TripleTOF`).

## Internal database version 2026-11-13

([10.5281/zenodo.24203577](https://doi.org/10.5281/zenodo.24203577)): molecule names cleaned with PubChem (`CID-Title` and `CID-Synonym-filtered` files): a real name is always kept; an empty name, an identifier (`CID n`, CAS number, vendor or registry code such as `Z…`, `AKOS…`, `SCHEMBL…`), an InChI or InChIKey written as the name, or a library annotation (`(known isomers: N; isobaric peaks: M)`, `; (Acyl-CoA); [M+H]+`, Dereplicator output) is replaced by the PubChem title of the molecule, otherwise by the cleaned name or by the first PubChem synonym that is a real name; development codes (`MK-6325`…) are kept; `CID n` names whose InChIKey is not in PubChem are emptied (497 003 names changed). Structures of 1 204 MoNA Acyl-CoA molecules repaired (their InChI was `InChI=1`, see below): InChI and SMILES recomputed by FragHub from the original MoNA InChI; when the InChIKey of the MoNA header had lost the stereochemistry of its own InChI, the key of the InChI is taken (127 molecules, one removed as already present). 7 948 489 molecules. A database already on disk is not replaced: delete `datas/internal_databases.parquet` to download this version.

## MoNA MSP: InChI no longer lost

The comment flag `"inchi=1"` of MoNA came after the real InChI (`"InChI=InChI=1S/…"`) and replaced it (`InChI=1`), so the InChIKey and the SMILES of these spectra were recomputed from the SMILES computed by MoNA, without stereochemistry (Acyl-CoA library). A valid InChI is no longer replaced by a value that is not an InChI.

## `(known isomers: N; isobaric peaks: M)` moved from the name to COMMENT

(GNPS multiplexed synthesis libraries): this note describes the annotation of the spectrum (a structure chosen among N isomers), not the molecule; it no longer reaches the name, nor the internal database, which would give it to every spectrum of the same InChIKey.

## Completion from the internal database

The name is always taken from the database (reference name, the same for all the spectra of a molecule); InChI, SMILES, formula and masses only when the field of the spectrum is empty. They were always overwritten, so a wrong row of the database reached every spectrum of the molecule.

## Decimal comma in the m/z of peaks

(MSP, MGF): `56,0495 20` is read as m/z 56.0495. The comma was accepted in the intensity only: no peak of these spectra was read, and they were deleted (`peaks list is empty`). The intensity must follow on the same line; files without a comma in their m/z are read exactly as before.

## SPLASH of the written spectrum

The SPLASH written in the outputs is computed on the peaks that are written, after the peak filters (peaks above the precursor, m/z range, maximum number of peaks). It was the SPLASH of the peaks of the input file: it no longer matched the written spectrum as soon as a filter removed a peak, and two spectra that became identical after filtering were not seen as duplicates (same SPLASH and InChIKey). The update check (`updates.json`) still uses the SPLASH of the input peaks, so existing output folders stay valid; their old spectra keep their old SPLASH until the project is reset. Deleted spectra keep the SPLASH of their input peaks in `DELETED_SPECTRUMS`.

## Computed values written with at most 8 decimals

, like the entropy: relative intensities (`0.16666667` instead of `0.16666666666666666`), recomputed precursor m/z (`195.08765156` instead of `195.08765155999998`), exact and average masses computed by RDKit (`893.696` instead of `893.6960000000009`), retention times converted to minutes. Values read from the input files are never rounded. The entropy is computed on these rounded intensities (the ones that are written): its last decimal can differ from the previous value for a few spectra.

## `Total deletions` message at the end of a run

It now counts the spectra deleted by the `Mass & Adduct Correction` step (low resolution MS2, MS2 chemical crash test), as the HTML report already did.

## Interface: invalid values and server errors shown

A filter or de novo field that is empty or not a number (`abc`, `1,234,5`, a negative value) is shown in red, keeps its last valid value and blocks the START button until it is corrected. Before, it was sent to the server as an empty value and the run was refused without any message, and an invalid de novo tolerance silently became 0 ppm. When the server refuses a run or cannot be reached, its message is now shown above the START button (it was only written to the developer console). A file already in the input list is no longer added a second time (it was read twice, and removing one copy removed the database name of the other).

## Automatic tests

(`TESTS.md`, `python run_tests.py`): unit tests of the Rust engine (`cargo test`), of the Python scripts (`pytest`) and of the interface (`vitest`: every tab, the progress screen, the start of a run, with Electron and the server replaced by fakes), tests of the whole engine on a few hand-written spectra with a two-molecule database (every deletion reason, the output libraries (DI written in the LC files), update, stop, options), and an end-to-end test that compares every output file with a reference.

## Structure of the spectrum tried before the database when its InChI cannot be computed

When RDKit fails on the InChI of a spectrum that also has a SMILES, its own SMILES is computed before falling back to the SMILES of the internal database (found by InChIKey). The spectrum keeps its own structure instead of taking the one of the database; when its SMILES fails too, the database is used as before.

## Internal database updated with FragHub

`datas/internal_database.json` now lists the versions published before (`previous_versions`). When the database on disk is one of them (for example after updating FragHub from git), it is replaced by the new version at the first start (download checked, old folder deleted once the new one is in place); if the download fails, the previous version is kept and the update is tried again at the next start. A database that is not a published version (recomputed locally) is still never replaced. `make_archive.py` carries the list over to each new version.

## RDKit cache from the internal database

A spectrum whose InChI is exactly the one of a row of the internal database marked `RDKIT_VERSION` (current RDKit version) takes the InChI, InChIKey, SMILES, formula and masses of that row instead of being recomputed (the tautomer search is about 95 % of the RDKit time). The mark is set by `renormalize_db.py` only on rows whose full computation from their own InChI gives back that InChI and these values, so the result is identical to the computation (checked on 22 621 molecules of real spectra: 0 differences, RDKit time 197 s → 105 s). Mixtures to desalt are always computed. `FRAGHUB_RDKIT_CACHE=0` turns it off. Needs a database version with the `RDKIT_VERSION` column; older databases are simply computed as before.

## Documentation

README checked against the application (filters in the order they are applied, with their default values, deletion reasons, tabs and buttons, input and output formats, badges), section on the internal database with its metrics and ontology sunbursts (`scripts/build_dataset/database_metrics.py`), `documentation/README.md` with snapshots of the component diagrams, and the development mode of `documentation/Documentation.md` corrected (Electron loads the generated pages and the compiled back-end; `npm run electron:dev` does not exist).

## Licences of third-party software

`scripts/third_party_licenses.py` writes `THIRD_PARTY_LICENSES.txt`: the licences of the Rust crates, of the Python packages of the back-end, of the conda packages of RDKit C++ whose libraries are bundled, of the npm packages compiled into the interface, and of CPython. `build_all.py` runs it before electron-builder, and the installer ships it next to `LICENSE` (`GUI/package.json`, `extraResources`). All these dependencies have permissive licences compatible with the CeCILL 2.1. The README and the Zenodo record state the terms of use of ClassyFire (free for research; commercial use or redistribution needs the authors' permission) and the citations of ClassyFire, NPClassifier, COCONUT and PubChem.

## Progress report keeps its position

During a run, the progress report scrolled down to the last line at each new message, even when the user had scrolled up to read an earlier step. It now follows the new lines only while the user is at the bottom (within 40 px); otherwise it stays where it is and a *Back to latest* button brings it back to the end.

## Source database guessed from the input file name

When a file is added in the INPUT tab, its database name is pre-filled from the file name, and stays editable. Recognized names: MSnLib (`msnlib` and its collections `enamdisc`, `enammol`, `mcebio`, `mcedrug`, `mcescaf`, `mcediv`, `nihnp`, `otavapep`, `targetmol`), MS-DIAL (`MSMS-Public…`), Spectraverse, MoNA, GNPS (`gnps`, `CCMSLIB`), MassBank (`massbank`, `MSBNK`), HMDB, NIST and Respect; anything else gives `Unknown`, as before. Only the file name is read (not the folders), and a word must start the name or follow a non-letter, so `monacolin.mgf` is not taken for MoNA. A name already chosen is never replaced. MSnLib, MS-DIAL and Spectraverse are added to the list.

## Internal database version 2026-11-25

([10.5281/zenodo.24535407](https://doi.org/10.5281/zenodo.24535407)): every structure re-normalized with RDKit 2026.09.1 by `renormalize_db.py` (1,066 InChIKeys, 3,906 SMILES and 815 formulas changed compared with version 2026-11-13), then `dedupe_db.py` run again; 7,948,412 molecules. The exact masses of 1,199 molecules added from the spectral libraries (`part_0016.parquet`) were the mass of the [M+H]+ ion (+1.0073): they are now the mass of the molecule. 7,469,680 rows are marked `RDKIT_VERSION` for the RDKit cache. 142 very large molecules whose canonical tautomer RDKit could not compute in 5 minutes keep their previous values, without the `RDKIT_VERSION` mark (new option `FRAGHUB_RENORM_KEEP_TOO_LONG=1` of `renormalize_db.py`, with `FRAGHUB_RENORM_MAX_SECS`). Checked: same rows, no column other than the six structure columns changed, 142 kept molecules unchanged; a 20 % sample of the spectral libraries gives byte-identical outputs with and without the RDKit cache (RDKit step 9 min 12 s -> 2 min 09 s, whole run 10 min 59 s -> 3 min 57 s).

## InChI mixtures of same-formula components

The InChI of a mixture whose components have the same formula has no dot: the components are written under one formula with their number (`InChI=1S/2C42H80NO10P/…`, two phosphatidylserine isomers). Such an InChI was not recognized as a mixture, so it was desalted once, with the m/z of the first spectrum met, and that result was given to every spectrum of the molecule; since the order of the molecules changes from one run to the next, two runs could give different results (3 spectra of the 20 % sample). It is now recognized as a mixture and desalted with the m/z of each spectrum, like a mixture written with a dot. The internal database is not affected (it is computed without m/z, so without desalting).

## Progress in MB/s and GB/s for file reading and writing

The progress bars of the steps that read or write files are shown in MB or GB and in MB/s or GB/s (decimal units, like the sizes of Zenodo), in the interface and in the command line. Reading (MSP, MGF, JSON, JSONL, CSV): the engine reports the bytes read and the size of the file. CSV files used to be read twice (a first pass only counted their lines for the total of the bar); they are now read once. Writing (CSV, MSP, JSON, mzSpecLib): the percentage and the remaining time still come from the number of spectra written, which is exact, and the bytes written are shown next to it with the writing speed (`1200 of 5000 spectra | 1.42 GB written`, `355.0 MB/s`); for mzSpecLib, written by Python, the bytes are the growth of the output files on disk. The other steps keep their counts of spectra or molecules.

## HTML report redesigned

The report written at the end of a run (`report_<date>.html`) has a sober, scientific layout: white page, numbered sections with a short explanation, tables with aligned numbers, numbered figures with captions, the qualitative palette of the internal database sunbursts and unknown values in light grey. Its header gives the date, the processing time, the versions of FragHub and RDKit, and the version and DOI of the internal database. Sections: input files (format, source database, size, spectra kept), processing parameters, spectrum filtering (removal reasons, as a chart and a table), output libraries (a tree drawn without any library and a table, spectra and distinct InChIKeys), source databases and their intersections (UpSet plot), chemical classes (ClassyFire and NPClassifier sunbursts and the share of classified spectra per level), instruments (manufacturers and the 20 most frequent models) and metadata completeness. All data are written once as a JSON object; the tables and the library tree are built without external library and stay readable offline, only the charts need Plotly from the internet. Fixed on the way: a missing closing tag nested the last sections inside the ontology section; the lines of the library tree no longer joined the boxes since DI was added; the total of distinct InChIKeys was the sum of the libraries (a molecule present in several libraries was counted several times); the instrument tree was unreadable.

## Command line: source database and redirected output

In command line mode (`--cli`), the database name of each input file is guessed from its name with the same rules as the INPUT tab of the interface (`scripts/database_name.py`); it used to be `Unknown` for every spectrum, so the report showed a single « NOT FOUND » database. When the output is redirected (to a file, or through `Tee-Object`), it is written in UTF-8: the progress bar characters made Python stop on a `charmap` error under Windows.
