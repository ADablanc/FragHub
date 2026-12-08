"""Synchronizes the FragHub version number throughout the project.

SINGLE SOURCE: pyproject.toml (root), line `version = "..."` of the [project] section.

Usage:
    python sync_version.py            copies the pyproject.toml version everywhere
    python sync_version.py 2.1.0      changes the version in pyproject.toml, then copies it everywhere
    python sync_version.py --check    only checks (exit code 1 if a file is not up to date)

The build_backend.py, build_frontend.py and build_all.py scripts call it automatically.

Deliberately NOT modified: CHANGELOG.md (history), the "FragHub 2.0 introduces…" sentence of the README,
and the Zenodo download links of the README (they point to files already published: a new
number without a new Zenodo record would give dead links).
"""
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent
SOURCE = ROOT / "pyproject.toml"
VERSION_RE = r"\d+\.\d+\.\d+(?:[-.+][0-9A-Za-z.]+)?"

# (file, pattern, expected number of occurrences)
# Each pattern captures: (before)(version)(after). Only the "version" group is replaced.
TARGETS = [
    ("GUI/package.json", r'(\A\{\s*"name":\s*"FragHub",\s*"version":\s*")(' + VERSION_RE + r')(")', 1),
    ("GUI/package-lock.json", r'(\A\{\s*"name":\s*"FragHub",\s*"version":\s*")(' + VERSION_RE + r')(")', 1),
    ("GUI/package-lock.json", r'("":\s*\{\s*"name":\s*"FragHub",\s*"version":\s*")(' + VERSION_RE + r')(")', 1),
    ("scripts/fraghub_rust/Cargo.toml", r'(\[package\]\s*name\s*=\s*"fraghub_rust"\s*version\s*=\s*")(' + VERSION_RE + r')(")', 1),
    ("scripts/fraghub_rust/Cargo.lock", r'(name = "fraghub_rust"\r?\nversion = ")(' + VERSION_RE + r')(")', 1),
    ("scripts/fraghub_rust/pyproject.toml", r'(\[project\]\s*name\s*=\s*"fraghub-rust"\s*version\s*=\s*")(' + VERSION_RE + r')(")', 1),
    ("uv.lock", r'(name = "fraghub"\r?\nversion = ")(' + VERSION_RE + r')(")', 1),
    ("uv.lock", r'(name = "fraghub-rust"\r?\nversion = ")(' + VERSION_RE + r')(")', 1),
    ("README.md", r'(alt="FragHub Icon" /> )(' + VERSION_RE + r')()', 1),
    ("README.md", r'(^# FragHub\s+\()(' + VERSION_RE + r')(\))', 1),
    ("documentation/cmd_pyinstaller.txt", r'(FragHub_(?:Windows|macOS|Linux)_)(' + VERSION_RE + r')(_)', 5),
]


def _read(path):
    # newline="": keeps the original line endings (LF or CRLF), so as not to rewrite the whole file on Windows
    with open(path, encoding="utf-8", newline="") as f:
        return f.read()


def _write(path, text):
    with open(path, "w", encoding="utf-8", newline="") as f:
        f.write(text)


def read_source_version():
    text = _read(SOURCE)
    m = re.search(r'^\[project\][^\[]*?^version\s*=\s*"(' + VERSION_RE + r')"', text, re.M | re.S)
    if not m:
        sys.exit(f"✘ Cannot read the version in {SOURCE} ([project] section, line version = \"x.y.z\").")
    return m.group(1)


def write_source_version(new_version):
    text = _read(SOURCE)
    new_text, n = re.subn(r'(^\[project\][^\[]*?^version\s*=\s*")(' + VERSION_RE + r')(")',
                          lambda m: m.group(1) + new_version + m.group(3), text, count=1, flags=re.M | re.S)
    if n != 1:
        sys.exit(f"✘ Cannot write the version in {SOURCE}.")
    _write(SOURCE, new_text)


def sync(version, check_only=False, quiet=False):
    """Copies `version` into all the target files. Returns the list of files not up to date / modified."""
    changed, problems = [], []
    contents = {}
    for rel, pattern, expected in TARGETS:
        path = ROOT / rel
        if not path.exists():
            problems.append(f"{rel}: file not found")
            continue
        text = contents.get(rel) or _read(path)
        regex = re.compile(pattern, re.M)
        found = regex.findall(text)
        if len(found) != expected:
            problems.append(f"{rel}: {len(found)} occurrence(s) found instead of {expected} (pattern to review)")
            contents[rel] = text
            continue
        if any(v != version for _, v, _ in found):
            text = regex.sub(lambda m: m.group(1) + version + m.group(3), text)
            if rel not in changed:
                changed.append(rel)
        contents[rel] = text

    if not check_only:
        for rel in changed:
            _write(ROOT / rel, contents[rel])

    if not quiet or changed or problems:
        verb = "not up to date" if check_only else "updated"
        if changed:
            print(f"Version {version} — files {verb}:")
            for rel in changed:
                print(f"  • {rel}")
        elif not quiet:
            print(f"Version {version} — all files are already up to date.")
        for p in problems:
            print(f"  ⚠ {p}")
    return changed, problems


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("-")]
    check_only = "--check" in sys.argv
    if "-h" in sys.argv or "--help" in sys.argv:
        print(__doc__.strip())
        return 0
    if args:
        new_version = args[0]
        if not re.fullmatch(VERSION_RE, new_version):
            sys.exit(f"✘ Invalid version: {new_version!r} (expected format: 2.1.0)")
        if check_only:
            sys.exit("✘ --check cannot be used with a version number.")
        write_source_version(new_version)
        print(f"pyproject.toml → version {new_version}")
    version = read_source_version()
    changed, problems = sync(version, check_only=check_only)
    if problems:
        return 1
    if check_only and changed:
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
