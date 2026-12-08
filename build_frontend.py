"""Rebuilds the FragHub interface (Nuxt) into GUI/.output/public.

Usage:   python build_frontend.py           (npm install if needed, then npm run generate)
         python build_frontend.py --dry-run (shows the commands without running anything)
"""
import sys

from build_utils import GUI_DIR, main_wrapper, require_tool, run, step


def npm():
    return require_tool("npm", "Install Node.js: https://nodejs.org")


def install_deps_if_needed():
    if not (GUI_DIR / "node_modules").exists():
        run([npm(), "install"], cwd=GUI_DIR, title="Installing dependencies (npm install)")


def build_frontend():
    """Rebuilds the FragHub interface (Nuxt) into GUI/.output/public.

Usage:   python build_frontend.py [--dry-run]"""
    step("Front end: Nuxt interface (npm run generate)")
    install_deps_if_needed()
    run([npm(), "run", "generate"], cwd=GUI_DIR, title="Generating GUI/.output/public")


if __name__ == "__main__":
    sys.exit(main_wrapper(build_frontend))
