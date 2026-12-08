"""Runs all the FragHub tests: Rust engine (cargo test), Python (pytest), interface (vitest).

Usage:   python run_tests.py                  everything
         python run_tests.py --rust           only the Rust engine
         python run_tests.py --python         only the Python tests (tests/ folder)
         python run_tests.py --gui            only the interface (GUI/)
         python run_tests.py --rust adduct    a filter: only the tests whose name contains "adduct"
         python run_tests.py --fast           without the end-to-end test (all of FragHub, one to two minutes)
         python run_tests.py --dry-run        shows the commands without running them

The script itself sets up what the tests need (nothing to type beforehand):
  - Windows: RDKit C++ DLLs (~/rdkit_cpp/Library/bin or RDKIT_PREFIX) and Python DLL (python3xx.dll) in PATH;
  - macOS / Linux: linking with libpython (PyO3 does not do it for a Python module).
See TESTS.md for details.
"""
import os
import subprocess
import sys
import time

from build_utils import (DRY_RUN, GUI_DIR, IS_WINDOWS, RDKIT_PREFIX, ROOT, RUST_DIR, BuildError, fail, format_duration,
                         ok, require_tool, step, venv_bin)

PARTS = ("--rust", "--python", "--gui")
FAST = "--fast" in sys.argv


def venv_python_info():
    """Base folder, library folder and version of the .venv Python (the one PyO3 uses)."""
    code = ("import sys, sysconfig; print(sys.base_prefix); print(sysconfig.get_config_var('LIBDIR') or ''); "
            "print(sysconfig.get_config_var('LDVERSION') or sysconfig.get_python_version())")
    out = subprocess.run([str(venv_bin("python")), "-c", code], capture_output=True, text=True, check=True).stdout
    base, libdir, ldversion = (out.splitlines() + ["", "", ""])[:3]
    return base, libdir, ldversion


def test_env():
    """Environment variables of the tests (see the header)."""
    env = os.environ.copy()
    env["RDKIT_PREFIX"] = str(RDKIT_PREFIX)
    if DRY_RUN or not venv_bin("python").exists():
        return env
    base, libdir, ldversion = venv_python_info()
    if IS_WINDOWS:
        rdkit_bin = RDKIT_PREFIX / "Library" / "bin"
        # RDKit C++ first: another, older RDKit in PATH (conda environment) has DLLs with the same names
        env["PATH"] = os.pathsep.join([str(rdkit_bin), base, env.get("PATH", "")])
    else:
        flags = f"-L {libdir} -l dylib=python{ldversion} -C link-arg=-Wl,-rpath,{libdir}"
        env["RUSTFLAGS"] = (env.get("RUSTFLAGS", "") + " " + flags).strip()
        lib = str(RDKIT_PREFIX / "lib")
        key = "DYLD_LIBRARY_PATH" if sys.platform == "darwin" else "LD_LIBRARY_PATH"
        env[key] = os.pathsep.join(p for p in (lib, env.get(key, "")) if p)
    return env


def launch(cmd, cwd, env):
    cmd = [str(c) for c in cmd]
    print(f"  $ (cd {cwd}) {' '.join(cmd)}", flush=True)
    if DRY_RUN:
        return True
    return subprocess.run(cmd, cwd=cwd, env=env).returncode == 0


def rust(env, filters):
    step("Rust engine: cargo test")
    cargo = require_tool("cargo", "Install Rust: https://rustup.rs")
    if not (RDKIT_PREFIX / ("Library" if IS_WINDOWS else "") / "include" / "rdkit").is_dir() and not DRY_RUN:
        raise BuildError(f"RDKit C++ not found in {RDKIT_PREFIX} (see TESTS.md, \"What to install\").")
    return launch([cargo, "test", "--lib", *filters], RUST_DIR, env)


def python(env, filters):
    step("Python: pytest (tests/ folder)")
    py = venv_bin("python")
    if not py.exists() and not DRY_RUN:
        raise BuildError("Environment .venv not found: run \"uv sync\" at the project root.")
    cmd = [py, "-m", "pytest", "tests"]
    if filters:
        cmd += ["-k", " or ".join(filters)]
    if FAST:
        cmd += ["-m", "not end_to_end"]
    return launch(cmd, ROOT, env)


def gui(env, filters):
    step("Interface: vitest (GUI/)")
    import json
    with open(GUI_DIR / "package.json", encoding="utf-8") as f:
        scripts = json.load(f).get("scripts", {})
    if "test" not in scripts:
        print("  (no interface tests yet: nothing to run)")
        return None
    npm = require_tool("npm.cmd" if IS_WINDOWS else "npm", "Install Node.js: https://nodejs.org")
    # node_modules present but without Vitest (installed before the tests were added): same message
    vitest = GUI_DIR / "node_modules" / ".bin" / ("vitest.cmd" if IS_WINDOWS else "vitest")
    if not vitest.exists() and not DRY_RUN:
        raise BuildError("Interface test tools missing: run \"npm install\" in GUI/.")
    cmd = [npm, "run", "test"]
    if filters:
        cmd += ["--", "-t", filters[0]]
    return launch(cmd, GUI_DIR, env)


def main():
    if "-h" in sys.argv or "--help" in sys.argv:
        print(__doc__.strip())
        return 0
    args = [a for a in sys.argv[1:] if a not in ("--dry-run", "--fast")]
    chosen = [a for a in args if a in PARTS] or list(PARTS)
    filters = [a for a in args if a not in PARTS]
    start = time.time()
    results = {}
    try:
        env = test_env()
        for part, func in (("--rust", rust), ("--python", python), ("--gui", gui)):
            if part in chosen:
                results[part[2:]] = func(env, filters)
    except BuildError as e:
        fail(str(e))
        return 1
    except KeyboardInterrupt:
        fail("Interrupted by the user.")
        return 130
    print()
    for name, passed in results.items():
        if passed is None:
            print(f"  {name}: no tests")
        else:
            (ok if passed else fail)(f"{name}: {'all tests pass' if passed else 'at least one test fails (see above)'}")
    print(f"Duration: {format_duration(time.time() - start)}")
    return 0 if all(r is not False for r in results.values()) else 1


if __name__ == "__main__":
    sys.exit(main())
