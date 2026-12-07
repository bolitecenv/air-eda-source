const { contextBridge, ipcRenderer } = require('electron');
contextBridge.exposeInMainWorld('airDesktop', {
  homeTheme: theme => ipcRenderer.invoke('air-home-theme', theme),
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
  workspace: (action, id, teamId) => ipcRenderer.invoke('air-workspace', action, id, teamId),
});

contextBridge.exposeInMainWorld('airKicadModels', {
  read: (file, digest, size) => ipcRenderer.invoke('air-local-kicad-model', file, digest, size),
});
