# -*- coding: utf-8 -*-
"""
Re-normalizes the internal database (datas/internal_databases.parquet) with EXACTLY the RDKit processing
applied to the spectra: neutralization, standard InChI and InChIKey of the neutralized molecule, normalized
SMILES (canonical tautomer when it keeps the same InChI).

Rewritten columns: INCHI, INCHIKEY, SMILES, FORMULA, EXACTMASS, AVERAGEMASS. NAME and ontologies
are copied. The result is written into a NEW folder: the original database is not modified.

RDKit cache: the RDKIT_VERSION column receives the RDKit version on each row whose INCHI, recomputed,
gives back exactly that INCHI and all the values. FragHub then reuses these values for a spectrum that has
exactly the same InChI, instead of recomputing (same result, without the tautomer search). To be run again
on the whole database after an RDKit version change (otherwise the cache is no longer used: everything is recomputed).

The processing is long (several hours). It shows its progress and the slow molecules being processed
(also recorded in _molecules_lentes.tsv); Ctrl+C stops it, and running it again resumes at the exact molecule
(<name>.reprise files). The computer (Windows or macOS) does not go to sleep during the computation.

Usage (from the project root):
  Windows : .venv\\Scripts\\python.exe scripts\\build_dataset\\renormalize_db.py [--processes N] [output_dir]
  macOS   : .venv/bin/python scripts/build_dataset/renormalize_db.py [--processes N] [output_dir]

--processes N: splits the 16 files between N processes running at the same time (each one with
               number_of_cores / N threads). Default 1. On Windows, several processes can
               be faster than a single process with many threads.
By default, the output is scratch/renormalize_db/internal_databases.parquet; once checked, it
replaces datas/internal_databases.parquet.

Diagnostic mode (environment variable FRAGHUB_RENORM_MAX_SECS=N): the tautomer search for a
molecule is stopped after N seconds; the molecule is recorded in _molecules_trop_longues.tsv, without a result,
and its file is not written (it will be by a run without a time limit). Example on macOS:
  FRAGHUB_RENORM_MAX_SECS=300 .venv/bin/python scripts/build_dataset/renormalize_db.py
The molecules that RDKit does not let go of (very large aromatic systems) are recorded too, by a watchdog, and
the program ends without waiting for them.
Removal (FRAGHUB_RENORM_DROP_TOO_LONG=1, with the time limit): the molecules recorded in
_molecules_trop_longues.tsv are REMOVED from the output database and their files are written. Only use this
after checking that none of them is a natural product (COCONUT, LOTUS): those are computed without a limit.
Keep (FRAGHUB_RENORM_KEEP_TOO_LONG=1, with the time limit): the molecules recorded in _molecules_trop_longues.tsv
KEEP their original values, without an RDKIT_VERSION mark (the cache never reuses them), and their files are
written. Example on Windows (PowerShell), after a run with the time limit:
  $env:FRAGHUB_RENORM_MAX_SECS = "300"; $env:FRAGHUB_RENORM_KEEP_TOO_LONG = "1"
  .venv\\Scripts\\python.exe scripts\\build_dataset\\renormalize_db.py
"""
import argparse
import os
import subprocess
import sys
import time

# Same setting as scripts/FragHub.py: on Windows, give the folder of the RDKit C++ DLLs.
if sys.platform == 'win32' and not getattr(sys, 'frozen', False):
    _rdkit_bin = os.path.join(os.environ.get('RDKIT_PREFIX') or os.path.join(os.path.expanduser('~'), 'rdkit_cpp'), 'Library', 'bin')
    if os.path.isdir(_rdkit_bin):
        os.add_dll_directory(_rdkit_bin)

import fraghub_rust


_caffeinate = None


def keep_awake(on):
    """Prevents sleep while the computation runs: sleep depends on the keyboard and the mouse,
    not on processor activity. Windows: SetThreadExecutionState; macOS: caffeinate command."""
    global _caffeinate
    if sys.platform == 'win32':
        import ctypes
        ES_CONTINUOUS, ES_SYSTEM_REQUIRED = 0x80000000, 0x00000001
        ctypes.windll.kernel32.SetThreadExecutionState(ES_CONTINUOUS | (ES_SYSTEM_REQUIRED if on else 0))
    elif sys.platform == 'darwin':
        if on and _caffeinate is None:
            # -i: no sleep; -w: stops by itself when this process ends
            _caffeinate = subprocess.Popen(["caffeinate", "-i", "-w", str(os.getpid())])
        elif not on and _caffeinate is not None:
            _caffeinate.terminate()
            _caffeinate = None


root = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
src = os.path.join(root, "datas", "internal_databases.parquet")

parser = argparse.ArgumentParser(description="Re-normalizes the FragHub internal database.")
parser.add_argument("output_dir", nargs="?", default=os.path.join(root, "scratch", "renormalize_db", "internal_databases.parquet"))
parser.add_argument("--processes", type=int, default=1, help="number of processes (default: 1)")
parser.add_argument("--worker", default=None, help=argparse.SUPPRESS)  # internal use: files of one process
args = parser.parse_args()
dst = args.output_dir

# --- Worker process (started by the main process): only processes its own files ---
if args.worker is not None:
    files = [f for f in args.worker.split(",") if f]
    keep_awake(True)
    try:
        fraghub_rust.renormalize_internal_database(src, dst, files, os.environ.get("FRAGHUB_RENORM_PREFIX", "[P] "))
    except KeyboardInterrupt:
        sys.exit(1)
    finally:
        keep_awake(False)
    sys.exit(0)

# --- Main process ---
if os.path.abspath(src) == os.path.abspath(dst):
    sys.exit("ERROR: the output folder must be different from the original database.")
if os.path.exists(dst) and os.listdir(dst):
    print(f"{dst} already exists: what is already computed is kept, processing resumes where it stopped.")
    print("(To start over, delete this folder.)")

print(f"Original database: {src}")
print(f"Output           : {dst}")
t = time.time()
keep_awake(True)
try:
    if args.processes <= 1:
        rows, with_structure, key_changed, smiles_changed, failed, duplicates, marked = fraghub_rust.renormalize_internal_database(src, dst)
        print(f"\nFinished in {(time.time() - t) / 60:.1f} min.")
        print(f"  {rows} rows, of which {with_structure} with a structure")
        print(f"  {key_changed} InChIKeys changed, {smiles_changed} SMILES changed")
        print(f"  {failed} molecules unreadable by RDKit (original values kept)")
        print(f"  {duplicates} InChIKeys present on several rows (FragHub keeps the last one read)")
        print(f"  {marked} rows ready for the RDKit cache (RDKIT_VERSION column)")
    else:
        n = args.processes
        # Files still to do, split by size (the largest first, to the least loaded process)
        todo = [f for f in sorted(os.listdir(src)) if f.endswith(".parquet") and not os.path.exists(os.path.join(dst, f))]
        todo.sort(key=lambda f: -os.path.getsize(os.path.join(src, f)))
        buckets, loads = [[] for _ in range(n)], [0] * n
        for f in todo:
            k = loads.index(min(loads))
            buckets[k].append(f)
            loads[k] += os.path.getsize(os.path.join(src, f))
        threads = max(1, (os.cpu_count() or 1) // n)
        print(f"{n} processes of {threads} threads; files to do: {len(todo)}")
        procs = []
        for k, files in enumerate(buckets):
            if not files:
                continue
            env = dict(os.environ, RAYON_NUM_THREADS=str(threads), FRAGHUB_RENORM_PREFIX=f"[P{k + 1}] ")
            print(f"  P{k + 1} : {', '.join(files)}")
            procs.append(subprocess.Popen([sys.executable, os.path.abspath(__file__), "--worker", ",".join(files), dst], env=env))
        try:
            codes = [p.wait() for p in procs]
        except KeyboardInterrupt:
            for p in procs:
                p.wait()
            sys.exit("\nStopped (Ctrl+C). Running the script again resumes where it stopped.")
        if any(codes):
            sys.exit("\nA process stopped with an error (see above). Running the script again resumes where it stopped.")
        # All files are done: this last pass recomputes nothing and counts the duplicate InChIKeys
        duplicates = fraghub_rust.renormalize_internal_database(src, dst)[5]
        print(f"\nFinished in {(time.time() - t) / 60:.1f} min (details per file above).")
        print(f"  {duplicates} InChIKeys present on several rows (FragHub keeps the last one read)")
except KeyboardInterrupt:
    sys.exit("\nStopped (Ctrl+C). Running the script again resumes where it stopped.")
finally:
    keep_awake(False)
