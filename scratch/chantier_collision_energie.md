# Collision energy work item

Normalization of the collision energy (COLLISIONENERGY) and of the fragmentation method
(FRAGMENTATIONMETHODE), and inventory of the fields that carry them in the sources.
(Copy of the project document `claude/chantier-collision-energie.md`, which is the reference.)
- Step 1 (DONE, 2026-11-09): the readers get every energy from the sources (final audit: no real
  loss left; remaining cases explained below).
- Step 2 (coded on 2026-11-09 / 10, `normalizer/normalize_collision_energy.rs`, steps 3b and 15 of
  values_normalizer; checked on the sample on 2026-11-10, not committed): make the writing uniform, **without
  unit conversion**, and fill in the fragmentation method.

## Step 2 — rules (Axel's decisions, 2026-11-09 / 10)

- **No unit conversion**: eV stays eV, V stays V, kV stays kV.
- **Useless decimals removed**: `20.0` → `20`, `0.60` → `0.6`; real decimals stay (`17.6`).
- **Percentages, NCE, "nominal" → `NCE`**: `75 % (nominal)`, `75%`, `35  (nominal)`, `30.0 NCE`, `10(NCE)`,
  `NCE=80%` → `75 NCE`, `35 NCE`, `30 NCE`, `10 NCE`, `80 NCE`.
- **Single value**: `number space unit` (`35 eV`, `20 V`, `75 NCE`); without a unit: the number alone (`40`).
- **Several energies**: separated by `/`, then the unit. The word "Ramp" / "Stepped" only when the source
  says so or the writing makes it obvious; otherwise a neutral list:
  - `Ramp`: "ramp", "ramped", arrow `->`, "… to …", or exactly two values joined by a dash
    (`Ramp 5-60 V` → `Ramp 5/60 V`, `10->20V` → `Ramp 10/20 V`, `20-40eV` → `Ramp 20/40 eV`, `30-50` → `Ramp 30/50`);
  - `Stepped`: "stepped", or three or more values joined by dashes (Thermo: `HCD (NCE 20-30-40%)` →
    `Stepped 20/30/40 NCE`);
  - neutral: commas, bars, spaces, brackets, underscores (`[20.0, 30.0, 60.0]` → `20/30/60`, `-10, -35, -60V` →
    `-10/-35/-60 V`, `NCE_20_30_40` → `20/30/40 NCE`); GNPS `102040` → `10/20/40`; `CE75` → `75`.
- **Method written with the energy** (`35 CID`, `65HCD`, `hcd30.00`, `HCD (NCE …)`): put in
  FRAGMENTATIONMETHODE if empty (in upper case), removed from the energy.
- **Analyzer written after the energy** (MassBank KWR `35 eV FT-MS`, `FT-MS II`, `IT-MS`): removed from the energy
  (`35 eV`), put in INSTRUMENTTYPE only if that field is empty (never overwritten; in the sample it is already
  `LC-ESI-ITFT`).
- **Left as they are**: `CE0`, `low` / `med` / `high`, `3 kV` and `Ramp 10-30 kV` (see below),
  `10-30V+20V` (GNPS), `scaled by m/z`, `scaled 80 (m/z=200) to 110 (m/z=120)`,
  `15, 30, 45, 60, 70 or 90 (nominal)` ("or": only one of these values, not a list), MoNA
  `6V (MSn); Ramp 15V-35V (MSe)`, any unrecognized writing.

- **spectraverse** (2026-11-10): according to the article, ramp = fields 1 and 2, steps = fields 1, 2, 3; written when
  read (`Ramp 20/40`, `Stepped 5.361791/8.042687/10.723583`), neutral list for any other combination.
  Sample: 302 ramps, 142 stepped. Unit `eV` (given by the article Gupta et al., Anal. Chem. 2026,
  doi 10.1021/acs.analchem.5c06256, missing from the file) added **only for a certain Spectraverse spectrum**:
  TITLE `SPECTRAVERSE` + digits, `NORMALIZED_COLLISION_ENERGY_*` fields present, numbers without a unit
  (Axel's decision, 2026-11-10).

## Fragmentation method (FRAGMENTATIONMETHODE) — rules (2026-11-10)

- Recognized abbreviations: HCD, CID, CAD, ETD, ECD, EAD, EID, UVPD, IRMPD, PQD, EThcD, ETciD; "in source CID" →
  `in-source CID`. Never a raw search: isolated abbreviation (no letter stuck to it), in upper case outside the
  method fields, never a PubChem identifier (`CID 638`, `CID:102004382`, `pubchem cid=…`).
- Read (if the field is empty) from: the energy, the instrument and its type (GNPS "HCD; Lumos"), the instrument
  hints, the origin / the library (MoNA `library`, `tags`, `origin`), the origin written in the comment
  (MS-DIAL "origin=…", MoNA MSP `"origin=uvpd.msp"`), and the GNPS name (`Catechin_HCD40_170906`).
- Several methods cited: nothing, unless only one starts a library or file name
  ("HCD natural product library, acquired in adjunct with UVPD library" → HCD).
- Value already written: an abbreviation alone goes to upper case (`cid` → `CID`); written otherwise, kept as is
  (`LOW-ENERGY CID`); **not a method → emptied** (MoNA NIST-Glycan `IT/ion trap`, `IT-FT/ion trap with FTMS`,
  analyzers; Axel's decision: nothing but a method in this field).
- No deduction from the instrument (Q Exactive → HCD): not decided.
- Left: MS3 with two methods (`…_CID25_MS3-465_HCD100_…`), `CID90; (Acyl-CoA)` (MoNA022285), GNPS
  `source_file`.
- GNPS: the spectra with the method in the instrument ("CID; Velos", "HCD; Lumos") almost all have no
  structure (lipids, "Spectral Match") and are deleted before (`no_inchi_smiles_or_inchikey.csv`); normal empty value.

## Step 1 — reader audit (PC, `scratch/formats_test/ce_audit.py`, report `OUT_INFO/energies_collision.txt`;
copy of the script in the project: `claude/scripts/ce_audit.py`, without the "PERDUS ex." line added later;
method audit: `scratch/formats_test/fm_audit.py`, report `OUT_INFO/methodes_fragmentation.txt`)

| Source | matched | lost before | lost after | remaining |
|---|---|---|---|---|
| MSnLib 2024 (16 files) | cannot be matched | — | — | output 0 % empty, same forms as the source |
| MSnLib 2025 / targetmol | 12 030 | 0 | 0 | |
| GNPS JSON / MGF / MSP | ~15 200 | 12 / 14 / 12 | 3 / 0 / 0 | JSON: energy only in `source_file` (ignored) |
| MS-DIAL VS19 neg / pos | 2 095 / 4 382 | 0 / 0 | 0 / 0 | |
| MassBank NIST | 7 360 | 0 | 0 | |
| MassBank RIKEN | 7 391 | 14 | 0 | |
| Metaboanalyst NEG / POS | 24 279 / 20 043 | 2 / 24 | 2 / 9 | identifiers given to two spectra (not a loss) |
| Metaboanalyst predicted | ~25 000 | 0 | 0 | |
| MoNA JSON / MSP | ~19 590 | 8 / 10 | 3 / 5 | DNAAdduct ("collision energy = 0", intended empty value); "CID90; (Acyl-CoA)" (ambiguous, left); false positives of the script |
| spectraverse | 19 513 | 3 | 0 | |

Fixed on 2026-11-09 (committed): energy with unit at the end of the name (GNPS / Metaboanalyst), MS-DIAL pieces
"CE 20V" / "30eV" / "CE0", energy in the comment if the field is empty (MassBank "repeated ion
fragments at 30.0 NCE", "CollisionEnergy:…", "CE:Ramp 5-60 V", "collisionenergy=90"), MoNA fields
`collision energy voltage` / `level` / `stepped nce` / `hcd` / `collision energies`; never for a GC / EI spectrum.

Decisions: DNAAdduct "collision energy = 0" left empty; "CID90; (Acyl-CoA)" left as is.
Not collision energies: `collision energy spread`, `collision gas`, EI `ionization energy` (70 eV), cone /
capillary / source / spray / lens voltages. To ignore: GNPS `source_file`. spectraverse: only
`collision_energy_1/2/3` (eV, article PMC12903054), not the NCE.
**`3 kV` is a real collision energy** (fixed on 2026-11-10): MassBank Kyoto Univ CA…, FAB on a JEOL
JMS-HX110 magnetic sector instrument (`FAB-EBEB`), collision at a few keV; kept. `Ramp 10-30 kV`
(MSBNK-NILU-NL0484, Orbitrap Exploris): probably a mistake in the source, left as is (we do not guess).
