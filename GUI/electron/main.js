import { app, BrowserWindow, ipcMain, dialog, protocol, net, Menu } from 'electron'
import fs from 'fs'
import path from 'path'
import { spawn } from 'child_process'
import { fileURLToPath, pathToFileURL } from 'url'

const __filename = fileURLToPath(import.meta.url)
const __dirname = path.dirname(__filename)

let pythonProcess = null
let splashWindow = null
let mainWindow = null

// --- CRUCIAL STEP: register the protocol BEFORE startup ---
protocol.registerSchemesAsPrivileged([
    { scheme: 'app', privileges: { secure: true, standard: true, supportFetchAPI: true, bypassCSP: true, corsEnabled: true } }
])

// ---------------------------------------------------------------
// Backend Python
// ---------------------------------------------------------------
function startPythonServer() {
    let exePath = '';

    // 1. Detect the OS (win32 for Windows, darwin for Mac)
    const isWindows = process.platform === 'win32';

    // 2. Adapt the executable name
    const backendName = isWindows ? 'FragHub_Backend.exe' : 'FragHub_Backend';

    if (app.isPackaged) {
        exePath = path.join(process.resourcesPath, 'bin', backendName);
    } else {
        exePath = path.join(__dirname, '../../scripts/dist/FragHub_Backend', backendName);
    }

    if (!fs.existsSync(exePath)) {
        console.error("❌ CRITICAL ERROR: executable not found:", exePath);
        return;
    }

    // On Mac, execute permissions sometimes have to be forced. Only if missing: in a Linux AppImage the
    // application is mounted read-only (chmod would fail with EROFS), and the file is already executable.
    if (!isWindows) {
        try {
            fs.accessSync(exePath, fs.constants.X_OK);
        } catch {
            try {
                fs.chmodSync(exePath, '755');
            } catch (e) {
                console.warn("Cannot change the executable permissions:", e);
            }
        }
    }

    pythonProcess = spawn(exePath, [], { stdio: 'inherit' });

    pythonProcess.on('error', (err) => {
        console.error("❌ FragHub startup error:", err);
    });
}

// ---------------------------------------------------------------
// Splash window — small, frameless, always on top
// ---------------------------------------------------------------
function createSplashWindow() {
    splashWindow = new BrowserWindow({
        width: 600,
        height: 750,
        frame: false,
        transparent: true,
        backgroundColor: '#00000000',
        resizable: false,
        alwaysOnTop: true,
        center: true,
        skipTaskbar: true,
        webPreferences: {
            nodeIntegration: false,
            contextIsolation: true
        }
    })

    splashWindow.loadFile(path.join(__dirname, 'Splash.html'))

    splashWindow.webContents.on('did-finish-load', () => {
        const iconPath = path.join(__dirname, '../app/assets/FragHub_icon.png').replace(/\\/g, '/')

        splashWindow.webContents.executeJavaScript(
            `if (document.getElementById('logo')) { 
            document.getElementById('logo').src = 'file:///${iconPath}' 
         }`
        ).catch(err => console.error("Splash logo error:", err))
    })
}

// ---------------------------------------------------------------
// Main window — created hidden, shown after the splash
// ---------------------------------------------------------------
function createMainWindow() {
    mainWindow = new BrowserWindow({
        title: 'FragHub',
        width: 1280,
        height: 720,
        show: false,
        webPreferences: {
            preload: path.join(__dirname, 'preload.cjs'),
            nodeIntegration: false,
            contextIsolation: true,
            webSecurity: false
        }
    })

    // Loading through the custom protocol
    mainWindow.loadURL('app://-/index.html');

    // mainWindow.webContents.openDevTools({ mode: 'detach' });

    mainWindow.once('ready-to-show', () => {
        mainWindow._nuxtReady = true
        maybeShowMain()
    })
}

// ---------------------------------------------------------------
// Polling backend
// ---------------------------------------------------------------
function waitForBackend() {
    let attempts = 0
    const MAX_ATTEMPTS = 60

    const poll = setInterval(async () => {
        attempts++
        try {
            const res = await fetch('http://127.0.0.1:8000/health')
            if (res.ok) {
                clearInterval(poll)

                // Internal database missing (source code without the database): the back-end downloads it, progress is shown
                if (!(await waitForDatabase())) return
                setSplashMessage("Loading internal databases…")

                try {
                    const initRes = await fetch('http://127.0.0.1:8000/init-data')
                    if (initRes.ok) {
                        mainWindow._backendReady = true
                        maybeShowMain()
                    } else {
                        setSplashMessage("Error loading databases. Please restart.")
                    }
                } catch (err) {
                    setSplashMessage("Error loading databases. Please restart.")
                    console.error("Database initialization error:", err)
                }
            }
        } catch {
            if (attempts >= MAX_ATTEMPTS) {
                clearInterval(poll)
                setSplashMessage("Backend unreachable. Please restart.")
            }
        }
    }, 1000)
}

// Waits until the internal database is on disk. The back-end starts its download on the first call to
// /database-status if it does not find it, and gives the message to show. Returns false on failure
// (the error message stays shown). A back-end without this route (old version): carry on as before.
async function waitForDatabase() {
    let failures = 0
    while (true) {
        try {
            const res = await fetch('http://127.0.0.1:8000/database-status')
            if (!res.ok) return true
            const status = await res.json()
            failures = 0
            if (status.state === 'ready') return true
            if (status.state === 'error') {
                setSplashMessage(status.message || "Error preparing the database. Please restart.")
                return false
            }
            if (status.message) setSplashMessage(status.message)
        } catch (err) {
            failures++
            if (failures >= 30) {
                setSplashMessage("Backend unreachable. Please restart.")
                return false
            }
        }
        await new Promise(resolve => setTimeout(resolve, 1000))
    }
}

function maybeShowMain() {
    if (!mainWindow?._nuxtReady || !mainWindow?._backendReady) return

    if (splashWindow && !splashWindow.isDestroyed()) {
        splashWindow.close()
        splashWindow = null
    }
    mainWindow.show()
}

function setSplashMessage(msg) {
    if (splashWindow && !splashWindow.isDestroyed()) {
        splashWindow.webContents.executeJavaScript(
            `if (document.getElementById('message')) { 
                document.getElementById('message').textContent = ${JSON.stringify(msg)} 
             }`
        ).catch(err => console.error("Splash message error:", err))
    }
}

// ---------------------------------------------------------------
// Startup
// ---------------------------------------------------------------
app.whenReady().then(() => {

    // Protocol interception for Nuxt
    protocol.handle('app', (request) => {
        let urlPath = request.url.slice(8); // Removes "app://-/"
        urlPath = urlPath.split('?')[0].split('#')[0]; // Strips any parameters
        const decodedPath = decodeURIComponent(urlPath);
        const finalPath = decodedPath || 'index.html';

        // 👇 THE FIX IS HERE 👇
        // In prod, the root is app.getAppPath(). In dev, the root is the parent folder of main.js (..)
        // Go up one folder (..) to leave "electron/" and find the project root
        const basePath = app.isPackaged ? app.getAppPath() : path.join(__dirname, '..');

        // Fetch the file locally from the generated folder
        const filePath = path.join(basePath, '.output', 'public', finalPath);
        return net.fetch(pathToFileURL(filePath).href);
    });

    // No menu bar (File, Edit, View, Window, Help) on Windows and Linux.
    // On macOS it is kept: it carries Cmd+Q and copy / paste in the text fields.
    if (process.platform !== 'darwin') {
        Menu.setApplicationMenu(null)
    }

    // 1. Splash.html right away
    createSplashWindow()

    // 2. Backend Python
    try {
        startPythonServer()
    } catch (err) {
        console.error("Critical error while starting the backend:", err)
    }

    // 3. Main window (hidden)
    createMainWindow()

    // 4. Polling backend
    waitForBackend()

    // IPC — file selection (InputTab)
    ipcMain.handle('dialog:openFiles', async () => {
        const { canceled, filePaths } = await dialog.showOpenDialog({
            title: 'Select input files',
            properties: ['openFile', 'multiSelections', 'createDirectory'],
            filters: [{ name: 'Spectrometry Files', extensions: ['json', 'jsonl', 'csv', 'msp', 'mgf'] }]
        })
        return canceled ? [] : filePaths
    })

    // IPC — folder selection (OutputTab)
    ipcMain.handle('dialog:openFolder', async () => {
        const { canceled, filePaths } = await dialog.showOpenDialog({
            title: 'Select output directory',
            properties: ['openDirectory', 'createDirectory']
        })
        return canceled ? null : filePaths[0]
    })
})

// ---------------------------------------------------------------
// Cleanup on exit
// ---------------------------------------------------------------
app.on('will-quit', () => {
    if (pythonProcess) {
        pythonProcess.kill()
    }
})