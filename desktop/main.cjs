const { app, BrowserWindow, dialog, session, shell } = require('electron');
const { spawn } = require('node:child_process');
const path = require('node:path');
const { createInterface } = require('node:readline');

// Keep Chromium's profile separate from AIR-eda's existing project database.
if (!app.commandLine.hasSwitch('user-data-dir')) {
  app.setPath('userData', path.join(app.getPath('appData'), 'AIR-eda Desktop'));
}

let child;
let editor;
let quitting = false;

function fail(message) {
  if (quitting) return;
  quitting = true;
  dialog.showErrorBox('AIR-eda', message);
  app.quit();
}

async function openEditor(origin) {
  const window = new BrowserWindow({
    width: 1440, height: 900, minWidth: 800, minHeight: 550,
    title: 'AIR-eda', show: false,
    webPreferences: { sandbox: true, contextIsolation: true, nodeIntegration: false },
  });
  editor = window;
  window.webContents.on('will-navigate', (event, url) => {
    if (new URL(url).origin !== origin) event.preventDefault();
  });
  window.webContents.setWindowOpenHandler(({ url }) => {
    if (new URL(url).protocol === 'https:') {
      shell.openExternal(url).catch(console.error);
    }
    return { action: 'deny' };
  });
  window.on('closed', () => { editor = undefined; });
  await window.loadURL(origin);
  window.show();
}

function start() {
  session.defaultSession.setPermissionRequestHandler((_contents, _permission, done) => done(false));
  const executable = process.platform === 'win32' ? 'air-eda.exe' : 'air-eda';
  child = spawn(path.join(process.resourcesPath, 'server', executable),
    ['--no-browser', '--exit-with-parent'], {
      env: { ...process.env, AIR_EDA_API_HOST: '127.0.0.1' },
      windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'],
    });
  let details = '';
  let started = false;
  child.stderr.on('data', data => { details = (details + data).slice(-1600); });
  child.on('error', error => fail(error.message));
  child.on('exit', () => {
    if (!quitting) fail((started ? 'The local server stopped.' :
      'Could not start AIR-eda. If the browser edition is running, close it and try again.') +
      (details ? '\n\n' + details.trim() : ''));
  });
  // Trust the address only after our own child has bound its socket.
  createInterface({ input: child.stdout }).on('line', line => {
    const match = /^AIR-eda: (http:\/\/127\.0\.0\.1:\d+)\/$/.exec(line);
    if (match && !started && !quitting) {
      started = true;
      openEditor(match[1]).catch(error => fail(error.message));
    }
  });
}

if (app.requestSingleInstanceLock()) {
  app.on('second-instance', () => {
    if (!editor) return;
    if (editor.isMinimized()) editor.restore();
    editor.show();
    editor.focus();
  });
  app.on('window-all-closed', () => app.quit());
  app.on('before-quit', () => { quitting = true; });
  app.on('will-quit', () => child?.stdin.end());
  app.whenReady().then(start).catch(error => fail(error.message));
} else {
  app.quit();
}
