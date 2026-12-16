const { contextBridge, ipcRenderer } = require('electron');

function subscribe(channel, callback) {
  const listener = (_event, payload) => callback(payload);
  ipcRenderer.on(channel, listener);
  return () => ipcRenderer.removeListener(channel, listener);
}

contextBridge.exposeInMainWorld('airDesktop', {
  displayLanguage: value => ipcRenderer.invoke('air-display-language', value),
  homeTheme: theme => ipcRenderer.invoke('air-home-theme', theme),
  onHomeThemeChange: callback => subscribe('air-home-theme-changed', callback),
  update: action => ipcRenderer.invoke('air-update', action),
  onUpdate: callback => subscribe('air-update-state', callback),
  onUpdateOpen: callback => subscribe('air-update-open', () => callback()),
  onMenuAction: callback => subscribe('air-menu-action', callback),
  onOpenZip: callback => subscribe('air-open-zip', callback),
  onOpenFolder: callback => subscribe('air-open-folder', callback),
  onToast: callback => subscribe('air-desktop-toast', callback),
  saveZip: (filename, bytes) => ipcRenderer.invoke('air-save-zip', filename, bytes),
  pickFolder: options => ipcRenderer.invoke('air-pick-folder', options),
  revealPath: targetPath => ipcRenderer.invoke('air-reveal-path', targetPath),
  workspace: (action, id, teamId) => ipcRenderer.invoke('air-workspace', action, id, teamId),
});

contextBridge.exposeInMainWorld('airKicadModels', {
  read: (file, digest, size) => ipcRenderer.invoke('air-local-kicad-model', file, digest, size),
});
