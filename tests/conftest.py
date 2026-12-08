# -*- coding: utf-8 -*-
"""Settings shared by all Python tests (pytest reads this file first).

- Modules of scripts/ and scripts/build_dataset/ are imported directly (`import internal_database`),
  as when FragHub runs them (set in pyproject.toml, [tool.pytest.ini_options] pythonpath).
- `tmp_path` (provided by pytest) gives each test a fresh temporary folder, deleted afterwards: a test never touches
  the repository or the real data.
- Windows: the Rust engine (fraghub_rust) needs the RDKit C++ DLLs. Since Python 3.8, PATH is no longer used to
  find the DLLs of a compiled module: the folder is added explicitly, as FragHub.py does.
- Tests that run the engine (test_pipeline.py, test_end_to_end.py) use the COMPILED engine installed
  in .venv, not the Rust sources. If a Rust source is newer than that engine, these tests stop and
  say so (fixture `engine_up_to_date`): otherwise they would test the old code and report that all is well.
"""
import datetime
import glob
import http.server
import importlib.util
import os
import sys
import threading

import pytest

if sys.platform == "win32":
    _rdkit_bin = os.path.join(os.environ.get("RDKIT_PREFIX") or os.path.join(os.path.expanduser("~"), "rdkit_cpp"),
                              "Library", "bin")
    if os.path.isdir(_rdkit_bin):
        os.add_dll_directory(_rdkit_bin)

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
RUST_DIR = os.path.join(ROOT, "scripts", "fraghub_rust")


def pytest_addoption(parser):
    parser.addoption("--update-reference", action="store_true", default=False,
                     help="end-to-end test: replace the reference output with the output of this run (intended change)")
    parser.addoption("--allow-stale-engine", action="store_true", default=False,
                     help="run the engine tests even if a Rust source is newer than the compiled engine")


def engine_file():
    """Compiled file of the installed Rust engine (fraghub_rust*.pyd on Windows, .so elsewhere), or None."""
    try:
        spec = importlib.util.find_spec("fraghub_rust")
    except (ImportError, ValueError):
        return None
    if spec is None or not spec.origin:
        return None
    if spec.origin.endswith((".pyd", ".so", ".dylib")):
        return spec.origin
    # Module installed as a folder (maturin develop): the compiled file is next to __init__.py
    found = [f for ext in ("pyd", "so") for f in glob.glob(os.path.join(os.path.dirname(spec.origin), "fraghub_rust*." + ext))]
    return found[0] if found else None


def newest_rust_source():
    """(modification time, path) of the newest engine source: src/ (Rust and C++), build.rs, Cargo.toml."""
    files = [os.path.join(RUST_DIR, n) for n in ("build.rs", "Cargo.toml")]
    for root, _, names in os.walk(os.path.join(RUST_DIR, "src")):
        files += [os.path.join(root, n) for n in names]
    dated = [(os.path.getmtime(f), f) for f in files if os.path.isfile(f)]
    return max(dated) if dated else None


def engine_state():
    """(engine file, build time, newer source or None). (None, None, None) without an engine."""
    engine = engine_file()
    if engine is None:
        return None, None, None
    built = os.path.getmtime(engine)
    newest = newest_rust_source()
    stale = newest[1] if newest and newest[0] > built else None
    return engine, built, stale


def pytest_report_header(config):
    engine, built, stale = engine_state()
    if engine is None:
        return "Rust engine: not installed (tests that run it are skipped)"
    line = "Rust engine: compiled on %s" % datetime.datetime.fromtimestamp(built).strftime("%d/%m/%Y at %H:%M")
    if stale:
        line += " — OLDER than %s: recompile (python build_backend.py --rust-only)" % os.path.relpath(stale, ROOT)
    return line


@pytest.fixture(scope="session")
def engine_up_to_date(request):
    """To be requested by every test that runs the compiled engine: fails if a Rust source was modified since the
    build. `--allow-stale-engine` overrides it (a change that only touches Rust tests, for example)."""
    engine, built, stale = engine_state()
    if stale and not request.config.getoption("--allow-stale-engine"):
        pytest.fail("The installed Rust engine (%s) is older than %s: this test would check the old code.\n"
                    "Recompile: python build_backend.py --rust-only\n"
                    "Or, if only Rust tests changed: add --allow-stale-engine"
                    % (datetime.datetime.fromtimestamp(built).strftime("%d/%m/%Y %H:%M"), os.path.relpath(stale, ROOT)),
                    pytrace=False)


class _FileHandler(http.server.BaseHTTPRequestHandler):
    """Small local HTTP server: serves one file, with or without resume (Range header), like Zenodo."""
    content = b""
    accept_range = True
    requests = []

    def do_GET(self):
        type(self).requests.append(self.headers.get("Range"))
        data, status = self.content, 200
        rng = self.headers.get("Range")
        if rng and self.accept_range:
            start = int(rng.split("=")[1].split("-")[0])
            data, status = self.content[start:], 206
        self.send_response(status)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *args):   # no server log in the test output
        pass


@pytest.fixture
def file_server():
    """Local HTTP server that serves `serve(content)`; returns (serve, address, handler class)."""
    handler = type("Handler", (_FileHandler,), {"requests": []})
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()

    def serve(content, accept_range=True):
        handler.content = content
        handler.accept_range = accept_range

    yield serve, "http://127.0.0.1:%d/archive.zip" % server.server_address[1], handler
    server.shutdown()
    server.server_close()
