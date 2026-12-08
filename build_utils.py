"""Shared helpers for the FragHub build scripts (build_backend.py, build_frontend.py, build_all.py).

This file is not meant to be run directly.
"""
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent
RUST_DIR = ROOT / "scripts" / "fraghub_rust"
SCRIPTS_DIR = ROOT / "scripts"
GUI_DIR = ROOT / "GUI"
VENV_DIR = ROOT / ".venv"
IS_WINDOWS = sys.platform == "win32"
# RDKit C++ (libraries and headers) installed with mamba, used to compile the Rust engine
RDKIT_PREFIX = Path(os.environ.get("RDKIT_PREFIX") or Path.home() / "rdkit_cpp")

DRY_RUN = "--dry-run" in sys.argv

_BLUE, _GREEN, _RED, _BOLD, _RESET = "\033[94m", "\033[92m", "\033[91m", "\033[1m", "\033[0m"
if IS_WINDOWS:
    os.system("")  # enables ANSI colors in the Windows console


class BuildError(Exception):
    pass


def step(title):
    print(f"\n{_BOLD}{_BLUE}=== {title} ==={_RESET}", flush=True)


def ok(msg):
    print(f"{_GREEN}✔ {msg}{_RESET}", flush=True)


def fail(msg):
    print(f"\n{_RED}{_BOLD}✘ {msg}{_RESET}", flush=True)


def venv_bin(name):
    """Path of an executable of the project venv (.venv/bin/x or .venv\\Scripts\\x.exe)."""
    folder = VENV_DIR / ("Scripts" if IS_WINDOWS else "bin")
    exe = folder / (name + (".exe" if IS_WINDOWS else ""))
    return exe


def ensure_venv():
    """Creates/syncs the venv with uv if it is missing."""
    if venv_bin("python").exists():
        return
    uv = shutil.which("uv")
    if not uv:
        raise BuildError(
            "Python environment not found (.venv) and 'uv' is not installed.\n"
            "Install uv (https://docs.astral.sh/uv/) then run again, or run 'uv sync' at the project root."
        )
    run([uv, "sync"], cwd=ROOT, title="Creating the Python environment (uv sync)")


# Folders where cargo / npm are often installed, in case PATH does not contain them
# (script started from PyCharm, VS Code, a double-click…).
_EXTRA_PATHS = [Path.home() / ".cargo" / "bin", Path("/opt/homebrew/bin"), Path("/usr/local/bin")]


def require_tool(name, hint):
    path = shutil.which(name)
    if not path:
        for folder in _EXTRA_PATHS:
            candidate = shutil.which(name, path=str(folder))
            if candidate:
                # also makes the folder visible to subprocesses (maturin calls cargo, npm calls node)
                os.environ["PATH"] = str(folder) + os.pathsep + os.environ.get("PATH", "")
                path = candidate
                break
    if not path:
        if DRY_RUN:
            print(f"  (warning: '{name}' not found on this machine)")
            return name
        raise BuildError(f"'{name}' not found. {hint}")
    return path


def run(cmd, cwd, title=None, env_extra=None):
    """Runs a command, shows its output live, stops if it fails."""
    cmd = [str(c) for c in cmd]
    if title:
        print(f"→ {title}")
    print(f"  $ (cd {cwd}) {' '.join(cmd)}", flush=True)
    if DRY_RUN:
        return
    env = os.environ.copy()
    if env_extra:
        env.update(env_extra)
    start = time.time()
    result = subprocess.run(cmd, cwd=cwd, env=env)
    if result.returncode != 0:
        raise BuildError(f"The command failed (code {result.returncode}): {' '.join(cmd)}")
    ok(f"done in {format_duration(time.time() - start)}")


def format_duration(seconds):
    m, s = divmod(int(seconds), 60)
    return f"{m} min {s:02d} s" if m else f"{s} s"


def sync_project_version():
    """Copies the pyproject.toml version throughout the project before building (see sync_version.py)."""
    import sync_version
    version = sync_version.read_source_version()
    step(f"Project version: {version}")
    _, problems = sync_version.sync(version, check_only=DRY_RUN, quiet=True)
    if problems:
        raise BuildError("Version synchronization impossible (see the ⚠ above).")
    ok("version checked (nothing written with --dry-run)" if DRY_RUN else "version synchronized")


def main_wrapper(func):
    """Runs a build function with error handling and an overall timer."""
    if "-h" in sys.argv or "--help" in sys.argv:
        print((func.__doc__ or "").strip())
        print("\nOption: --dry-run  shows the commands without running them.")
        return 0
    start = time.time()
    if DRY_RUN:
        print("(--dry-run mode: the commands are shown, not run)")
    try:
        sync_project_version()
        func()
    except BuildError as e:
        fail(str(e))
        return 1
    except KeyboardInterrupt:
        fail("Interrupted by the user.")
        return 130
    print(f"\n{_GREEN}{_BOLD}★ Build finished in {format_duration(time.time() - start)} ★{_RESET}")
    return 0
