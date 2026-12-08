# -*- mode: python ; coding: utf-8 -*-
import os
import sys

# Platform-specific icon: .icns on macOS, .ico on Windows and Linux.
# The icons are in GUI/app/assets (path relative to the folder of this .spec).
IS_MAC = sys.platform == "darwin"
ICON = os.path.join(SPECPATH, '..', 'GUI', 'app', 'assets', 'FragHub_icon.' + ('icns' if IS_MAC else 'ico'))

# The Rust engine is linked to RDKit C++ (installed with mamba in ~/rdkit_cpp or in RDKIT_PREFIX).
# PyInstaller looks for the DLLs a module depends on in PATH (Windows) or LD_LIBRARY_PATH / DYLD_LIBRARY_PATH:
# the RDKit library folder is added there so that it copies them into the executable,
# with their own dependencies (Boost, InChI, zlib…). Only those actually used are copied.
RDKIT_PREFIX = os.environ.get('RDKIT_PREFIX') or os.path.join(os.path.expanduser('~'), 'rdkit_cpp')
if sys.platform == 'win32':
    _rdkit_libs, _path_var = os.path.join(RDKIT_PREFIX, 'Library', 'bin'), 'PATH'
else:
    _rdkit_libs, _path_var = os.path.join(RDKIT_PREFIX, 'lib'), ('DYLD_LIBRARY_PATH' if IS_MAC else 'LD_LIBRARY_PATH')
if os.path.isdir(_rdkit_libs):
    os.environ[_path_var] = _rdkit_libs + os.pathsep + os.environ.get(_path_var, '')


# Bundled datas/ files: only those FragHub reads (scripts/fraghub_rust/src/loading_db.rs,
# scripts/internal_database.py). Before, all of datas/ was copied, including working folders (database backup
# "internal_databases.parquet.bak", NPClassifier models): the installer went over 2 GB, the NSIS limit
# ("failed creating mmap"). In the database folder, only the .parquet files are taken.
DATAS = os.path.join(SPECPATH, '..', 'datas')
_datas = [(os.path.join(DATAS, f), 'datas') for f in
          ('adduct_to_convert.csv', 'key_to_convert.csv', 'instruments_tree.json', 'internal_database.json')]
_db = os.path.join(DATAS, 'internal_databases.parquet')
_datas += [(os.path.join(_db, f), 'datas/internal_databases.parquet')
           for f in sorted(os.listdir(_db)) if f.endswith('.parquet')]


a = Analysis(
    ['FragHub.py'],
    pathex=['.'],
    binaries=[],
    datas=_datas + [('GUI/assets', 'GUI/assets')],
    hiddenimports=['uvicorn.logging', 'uvicorn.loops', 'uvicorn.loops.auto', 'uvicorn.protocols.http.auto', 'uvicorn.protocols.websockets.auto', 'mzspeclib_converter'],
    hookspath=[],
    hooksconfig={},
    runtime_hooks=[],
    excludes=[],
    noarchive=False,
    optimize=0,
)
pyz = PYZ(a.pure)

exe = EXE(
    pyz,
    a.scripts,
    [],
    exclude_binaries=True,
    name='FragHub_Backend',
    debug=False,
    bootloader_ignore_signals=False,
    strip=False,
    upx=True,
    console=False,
    disable_windowed_traceback=False,
    argv_emulation=False,
    target_arch=None,
    codesign_identity=None,
    entitlements_file=None,
    icon=[ICON],
)
coll = COLLECT(
    exe,
    a.binaries,
    a.datas,
    strip=False,
    upx=True,
    upx_exclude=[],
    name='FragHub_Backend',
)
# The .app bundle only makes sense on macOS
if IS_MAC:
    app = BUNDLE(
        coll,
        name='FragHub_Backend.app',
        icon=ICON,
        bundle_identifier=None,
    )
