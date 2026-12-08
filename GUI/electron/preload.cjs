const { contextBridge, ipcRenderer } = require('electron')

// Expose a global API named "electronAPI" to the Vue code
contextBridge.exposeInMainWorld('electronAPI', {
    selectFiles: () => ipcRenderer.invoke('dialog:openFiles'),
    selectFolder: () => ipcRenderer.invoke('dialog:openFolder')
})