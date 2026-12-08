// electron-builder hook (GUI/package.json, build.afterPack), run once the application folder is ready.
//
// Linux: FragHub starts without Chromium's sandbox (--no-sandbox). Recent Ubuntu versions (24.04 and later) forbid
// the unprivileged user namespaces the sandbox needs, and its fallback, the chrome-sandbox helper, must belong to
// root with the setuid bit, which an AppImage can never provide (it is mounted by the user in /tmp). Electron then
// stops at launch: "The SUID sandbox helper binary was found, but is not configured correctly".
// FragHub only displays its own local interface (no web pages from the Internet), so the sandbox adds little.
//
// The Electron executable is renamed <name>.bin and replaced by a small script that launches it with --no-sandbox:
// this works whatever the way FragHub is launched (double click, terminal, menu entry).
const fs = require('fs');
const path = require('path');

exports.default = async function afterPack(context) {
    if (context.electronPlatformName !== 'linux') return;
    const name = context.packager.executableName;
    const exe = path.join(context.appOutDir, name);
    fs.renameSync(exe, exe + '.bin');
    fs.writeFileSync(exe,
        '#!/bin/bash\n' +
        '# Launches FragHub without the Chromium sandbox (see GUI/build/afterPack.cjs)\n' +
        'HERE="$(dirname "$(readlink -f "$0")")"\n' +
        `exec "$HERE/${name}.bin" --no-sandbox "$@"\n`);
    fs.chmodSync(exe, 0o755);
};
