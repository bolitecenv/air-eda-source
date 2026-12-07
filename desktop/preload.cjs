const { contextBridge, ipcRenderer } = require('electron');
contextBridge.exposeInMainWorld('airDesktop', {
  update: action => ipcRenderer.invoke('air-update', action),
  onUpdate: callback => {
    const listener = (_event, state) => callback(state);
    ipcRenderer.on('air-update-state', listener);
    return () => ipcRenderer.removeListener('air-update-state', listener);
  },
  onUpdateOpen: callback => {
    const listener = () => callback();
    ipcRenderer.on('air-update-open', listener);
    return () => ipcRenderer.removeListener('air-update-open', listener);
  },
  workspace: (action, id) => ipcRenderer.invoke('air-workspace', action, id),
});
