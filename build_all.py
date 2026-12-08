"""Rebuilds all of FragHub: back end (Rust + PyInstaller), front end (Nuxt), then the Electron installer.

Usage:   python build_all.py                (everything)
         python build_all.py --skip-rust    (does not recompile the Rust code)
         python build_all.py --skip-backend (neither Rust nor PyInstaller: front end + installer)
         python build_all.py --skip-frontend
         python build_all.py --no-installer (stops before electron-builder)
         python build_all.py --dry-run      (shows the commands without running anything)

Result: GUI/dist_electron/ (.dmg on macOS, .exe on Windows, .AppImage on Linux)
"""
import sys

from build_backend import build_pyinstaller, build_rust, ensure_database
from build_frontend import build_frontend, npm
from build_utils import (BuildError, DRY_RUN, GUI_DIR, IS_WINDOWS, ROOT, SCRIPTS_DIR,
                         main_wrapper, run, step, venv_bin)

# electron-builder NSIS templates, modified before each installer build (see patch_nsis_templates)
NSIS_TEMPLATES = GUI_DIR / "node_modules" / "app-builder-lib" / "templates" / "nsis"
NSIS_PATCHES = [
    # List of installed files shown by default (electron-builder hid it, even without a button to open it)
    ("common.nsh",
     "ShowInstDetails nevershow\n",
     "ShowInstDetails show\n"),
    # The list of installed files stays visible during installation (electron-builder turned it off)
    ("installSection.nsh",
     "${IfNot} ${Silent}\n  SetDetailsPrint none\n${endif}\n",
     "# FragHub : la liste des fichiers installés reste affichée (patch_nsis_templates dans build_all.py)\n"),
    # Application files copied one by one by NSIS, instead of a 7z archive extracted by the Nsis7z
    # module: that module reset the progress bar to zero for its own progress (the bar
    # filled up, went back, then filled up again) and showed no file names.
    # The copy of the installer (1.2 GB) into AppData is removed: it is only used for the automatic updates
    # of electron-updater, which FragHub does not use.
    ("include/installer.nsh",
     "      !insertmacro extractEmbeddedAppPackage\n"
     "      # electron always uses per user app data\n"
     "      ${if} $installMode == \"all\"\n"
     "        SetShellVarContext current\n"
     "      ${endif}\n"
     "      !insertmacro copyFile \"$EXEPATH\" \"$LOCALAPPDATA\\${APP_INSTALLER_STORE_FILE}\"\n"
     "      ${if} $installMode == \"all\"\n"
     "        SetShellVarContext all\n"
     "      ${endif}\n",
     "      # FragHub : fichiers copiés un par un (patch_nsis_templates dans build_all.py, GUI/build/installer.nsh)\n"
     "      File /r \"${FRAGHUB_APP_DIR}\\*.*\"\n"),
]


def patch_nsis_templates(templates_dir=NSIS_TEMPLATES):
    """
    Modifies the electron-builder NSIS templates (in node_modules) for a more conventional Windows installer:
    a single progress bar, from start to finish, and the list of installed files. electron-builder has no
    option for this. No effect if already done; error if a template has changed (new electron-builder
    version): NSIS_PATCHES must then be reviewed.
    """
    for name, old, new in NSIS_PATCHES:
        path = templates_dir / name
        with open(path, encoding="utf-8", newline="") as f:
            text = f.read()
        eol = "\r\n" if "\r\n" in text else "\n"
        old_text, new_text = old.replace("\n", eol), new.replace("\n", eol)
        if old_text not in text and new_text in text:
            continue   # already modified by a previous build
        if text.count(old_text) != 1:
            raise BuildError(f"Unexpected electron-builder NSIS template: {path}\n"
                             "electron-builder has probably changed version: review NSIS_PATCHES in build_all.py.")
        if DRY_RUN:
            print(f"  (dry-run) modifying {path}")
            continue
        with open(path, "w", encoding="utf-8", newline="") as f:
            f.write(text.replace(old_text, new_text))


def build_installer():
    step("Electron installer (electron-builder)")
    backend = SCRIPTS_DIR / "dist" / "FragHub_Backend" / ("FragHub_Backend.exe" if IS_WINDOWS else "FragHub_Backend")
    if not backend.exists() and not DRY_RUN:
        raise BuildError(f"Compiled back end not found ({backend}). Run python build_backend.py first.")
    if not (GUI_DIR / ".output" / "public" / "index.html").exists() and not DRY_RUN:
        raise BuildError("Compiled front end not found (GUI/.output/public). Run python build_frontend.py first.")
    # Licenses of the software shipped with FragHub (copied into the installer: GUI/package.json, extraResources)
    run([str(venv_bin("python")), str(SCRIPTS_DIR / "third_party_licenses.py")], cwd=ROOT,
        title="Third-party software licenses (THIRD_PARTY_LICENSES.txt)")
    if IS_WINDOWS:
        patch_nsis_templates()   # NSIS is only used for the Windows installer
    run([npm(), "run", "build:electron"], cwd=GUI_DIR, title="Building the installer in GUI/dist_electron")


def build_all():
    """Rebuilds all of FragHub: back end, front end, Electron installer.

Usage:   python build_all.py [--skip-rust] [--skip-backend] [--skip-frontend] [--no-installer] [--dry-run]"""
    args = sys.argv
    if "--skip-backend" not in args:
        ensure_database()
        if "--skip-rust" not in args:
            build_rust()
        build_pyinstaller()
    if "--skip-frontend" not in args:
        build_frontend()
    if "--no-installer" not in args:
        build_installer()


if __name__ == "__main__":
    sys.exit(main_wrapper(build_all))
