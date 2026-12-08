"""Rebuilds the FragHub back end: Rust engine (maturin) then Python executable (PyInstaller).

Usage:   python build_backend.py            (Rust + PyInstaller)
         python build_backend.py --rust-only (just the Rust module, for testing in development)
         python build_backend.py --dry-run   (shows the commands without running anything)

Result: scripts/dist/FragHub_Backend/
"""
import os
import subprocess
import sys

from build_utils import (BuildError, DRY_RUN, IS_WINDOWS, RDKIT_PREFIX, ROOT, RUST_DIR, SCRIPTS_DIR, VENV_DIR, ensure_venv,
                         main_wrapper, require_tool, run, step, venv_bin)

# RDKit C++ install command, shown if it cannot be found
_RDKIT_INSTALL = ("mamba create -p \"{0}\" -c conda-forge librdkit-dev=2026.09.1 libboost-headers=1.90.0"
                  "\n  (micromamba uses the same syntax; see section 7 of the documentation)"
                  .format(RDKIT_PREFIX))


def rdkit_lib_dirs():
    """RDKit C++ folders: (headers, DLL or .so). Clear error if it is not installed."""
    base = RDKIT_PREFIX / "Library" if IS_WINDOWS else RDKIT_PREFIX
    include = base / "include" / "rdkit"
    libs = base / ("bin" if IS_WINDOWS else "lib")
    if not include.is_dir():
        raise BuildError(f"RDKit C++ not found in {RDKIT_PREFIX}.\n"
                         f"Install it with:\n  {_RDKIT_INSTALL}\n"
                         "or give its location with the RDKIT_PREFIX environment variable.")
    return include, libs


def ensure_database():
    """The internal database is no longer in the git repository: it is downloaded from Zenodo if it is missing
    (scripts/internal_database.py). PyInstaller then copies the whole datas/ folder into the executable."""
    step("Internal molecule database (datas/internal_databases.parquet)")
    if DRY_RUN:
        print("  (dry-run) checking the database, downloading it if it is missing")
        return
    sys.path.insert(0, str(SCRIPTS_DIR))
    import internal_database
    try:
        state = internal_database.ensure_internal_database(str(ROOT))
    except internal_database.InternalDatabaseError as e:
        raise BuildError(str(e))
    print("  internal database: " + {"reference": "reference version, already on disk",
                                 "differente": "local files different from the reference, kept as they are",
                                 "telechargee": "downloaded"}[state])


def build_rust():
    step("Back end 1/2: Rust engine (maturin develop --release)")
    require_tool("cargo", "Install Rust: https://rustup.rs")
    rdkit_lib_dirs()
    ensure_venv()
    maturin = venv_bin("maturin")
    cmd = [maturin, "develop", "--release"] if maturin.exists() else [venv_bin("python"), "-m", "maturin", "develop", "--release"]
    # VIRTUAL_ENV: tells maturin to install the module into the project .venv
    env = {"VIRTUAL_ENV": str(VENV_DIR), "RDKIT_PREFIX": str(RDKIT_PREFIX)}
    if sys.platform == "darwin":
        # macOS: no "strip" after linking. With recent Apple tools (SDK 27),
        # Cargo's default strip leaves the symbol table misaligned and macOS refuses to load
        # the module ("mis-aligned LINKEDIT string pool"). No effect on the compiled code or on the results.
        env["CARGO_PROFILE_RELEASE_STRIP"] = "false"
    run(cmd, cwd=RUST_DIR, title="Compiling and installing fraghub_rust into .venv", env_extra=env)
    if sys.platform == "darwin" and not DRY_RUN:
        # Checks at once that macOS accepts to load the module (otherwise the error would only appear at launch)
        check = subprocess.run([str(venv_bin("python")), "-c", "import fraghub_rust"], capture_output=True, text=True)
        if check.returncode != 0:
            raise BuildError("The compiled Rust module does not load:\n" + check.stderr.strip()[-1500:])


def build_pyinstaller():
    step("Back end 2/2: Python executable (PyInstaller)")
    ensure_venv()
    spec = SCRIPTS_DIR / "FragHub_Backend.spec"
    if not spec.exists():
        raise BuildError(f"File not found: {spec}")
    _, rdkit_libs = rdkit_lib_dirs()
    # The .spec adds the RDKit C++ DLLs to PATH so that PyInstaller copies them into the executable
    run([venv_bin("python"), "-m", "PyInstaller", "-y", spec.name], cwd=SCRIPTS_DIR,
        title="Building scripts/dist/FragHub_Backend",
        env_extra={"RDKIT_PREFIX": str(RDKIT_PREFIX)})
    # Check: without the RDKit DLLs, the executable would not start on a machine without mamba
    internal = SCRIPTS_DIR / "dist" / "FragHub_Backend" / "_internal"
    if IS_WINDOWS and not DRY_RUN and not any(internal.glob("RDKitGraphMol*.dll")):
        raise BuildError(f"The RDKit C++ DLLs were not copied into {internal} (looked for in {rdkit_libs}).")
    if sys.platform == "darwin" and not DRY_RUN:
        check_macos_bundle(internal, rdkit_libs)
    if sys.platform.startswith("linux") and not DRY_RUN:
        check_linux_bundle(internal, rdkit_libs)


def check_linux_bundle(internal, rdkit_libs):
    """Linux: the RDKit C++ libraries must be copied into the executable, and the Rust module must not depend on
    any library that cannot be found once LD_LIBRARY_PATH is cleared (as on a machine without mamba)."""
    if not any(internal.glob("libRDKitGraphMol*.so*")):
        raise BuildError(f"The RDKit C++ libraries were not copied into {internal} (looked for in {rdkit_libs}).")
    env = {k: v for k, v in os.environ.items() if k != "LD_LIBRARY_PATH"}
    missing = []
    for f in internal.rglob("fraghub_rust*.so"):
        # ldd: libraries loaded by the module; "not found" = missing from the executable
        out = subprocess.run(["ldd", str(f)], capture_output=True, text=True, env=env, cwd=f.parent).stdout
        missing += [line.split()[0] for line in out.splitlines() if "not found" in line]
    if missing:
        print("  ⚠ ldd cannot find, outside the executable: " + ", ".join(sorted(set(missing))[:10])
              + "\n    (fine if they sit next to it in _internal; check on the first launch of the AppImage)")
    print(f"  RDKit C++ correctly bundled in {internal}")


def check_macos_bundle(internal, rdkit_libs):
    """macOS: the RDKit C++ libraries must be copied into the executable, and no binary
    may still point to the RDKit C++ folder (otherwise the executable would only work on this machine)."""
    if not any(internal.glob("libRDKitGraphMol*.dylib")):
        raise BuildError(f"The RDKit C++ libraries were not copied into {internal} (looked for in {rdkit_libs}).")
    prefix = str(RDKIT_PREFIX)
    suspects = []
    for f in internal.rglob("*"):
        if f.is_symlink() or not f.is_file() or f.suffix not in (".so", ".dylib"):
            continue
        # otool -l lists the load paths (LC_RPATH, LC_LOAD_DYLIB) of a Mach-O binary
        out = subprocess.run(["otool", "-l", str(f)], capture_output=True, text=True).stdout
        if prefix in out:
            suspects.append(f.relative_to(internal).as_posix())
    if suspects:
        raise BuildError("These binaries of the executable still point to " + prefix + ":\n  "
                         + "\n  ".join(suspects[:10]))
    print(f"  RDKit C++ properly bundled, no path to {prefix}")


def build_backend():
    """Rebuilds the FragHub back end: Rust (maturin) then PyInstaller.

Usage:   python build_backend.py [--rust-only] [--dry-run]"""
    ensure_database()
    build_rust()
    if "--rust-only" not in sys.argv:
        build_pyinstaller()


if __name__ == "__main__":
    sys.exit(main_wrapper(build_backend))
