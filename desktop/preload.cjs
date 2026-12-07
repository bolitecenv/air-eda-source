const { contextBridge, ipcRenderer } = require('electron');
contextBridge.exposeInMainWorld('airDesktop', {
  workspace: (action, id) => ipcRenderer.invoke('air-workspace', action, id),
});
