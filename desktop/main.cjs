const { app, BrowserWindow, clipboard, dialog, ipcMain, Menu, MenuItem, session, shell } = require('electron');
const { createCloudWorkspace } = require('./cloud.cjs');
const { spawn } = require('node:child_process');
const path = require('node:path');
const fs = require('node:fs');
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

function addMcpMenu(origin) {
  const command = process.execPath;
  const args = [path.join(process.resourcesPath, 'mcp', 'dist', 'index.js')];
  const env = { ELECTRON_RUN_AS_NODE: '1', AIR_EDA_API_BASE: origin };
  const config = { mcpServers: { 'air-eda-local': { command, args, env } } };
  const toml = [
    '[mcp_servers.air-eda-local]',
    `command = ${JSON.stringify(command)}`,
    `args = ${JSON.stringify(args)}`,
    '[mcp_servers.air-eda-local.env]',
    ...Object.entries(env).map(([key, value]) => `${key} = ${JSON.stringify(value)}`),
  ].join('\n');
  const ja = app.getLocale().startsWith('ja');
  const menu = Menu.getApplicationMenu() ?? Menu.buildFromTemplate([
    ...(process.platform === 'darwin' ? [{ role: 'appMenu' }] : []),
    { role: 'fileMenu' }, { role: 'editMenu' }, { role: 'viewMenu' }, { role: 'windowMenu' },
  ]);
  menu.append(new MenuItem({ label: 'MCP', submenu: [
    { id: 'copy-mcp-json', label: ja ? '接続設定をコピー（JSON）' : 'Copy connection settings (JSON)',
      click: () => clipboard.writeText(JSON.stringify(config, null, 2)) },
    { id: 'copy-mcp-toml', label: ja ? 'Codex 用の設定をコピー（TOML）' : 'Copy Codex settings (TOML)',
      click: () => clipboard.writeText(toml) },
  ] }));
  Menu.setApplicationMenu(menu);
}

async function openEditor(origin) {
  const window = new BrowserWindow({
    width: 1440, height: 900, minWidth: 800, minHeight: 550,
    title: 'AIR-eda', show: false, titleBarStyle: 'hidden',
    titleBarOverlay: process.platform === 'darwin' ? true :
      { color: '#292c2e', symbolColor: '#f3f2ee', height: 36 },
    webPreferences: { preload: path.join(__dirname, 'preload.cjs'), sandbox: true, contextIsolation: true, nodeIntegration: false },
  });
  editor = window;
  const override = process.env.AIR_EDA_TEST_CLOUD_ORIGIN;
  const cloud = override && /^http:\/\/127\.0\.0\.1:\d+$/.test(override) ? override : 'https://air-eda.bolitec.online';
  const workspace = createCloudWorkspace({ local: origin, cloud, directory: app.getPath('userData'),
    openBrowser: url => shell.openExternal(url) });
  ipcMain.handle('air-local-kicad-model', (event, file, digest, size) => {
    if (event.sender !== window.webContents || event.senderFrame !== window.webContents.mainFrame ||
        new URL(event.senderFrame.url).origin !== origin) throw new Error('Invalid editor frame');
    return require('./kicad-models.cjs').localStep(file, digest, size);
  });
  ipcMain.handle('air-workspace', (event, action, id, teamId) => {
    if (event.sender !== window.webContents || event.senderFrame !== window.webContents.mainFrame ||
        new URL(event.senderFrame.url).origin !== origin) throw new Error('Invalid editor frame');
    return workspace(action, id, teamId);
  });
  // The loopback port can change between launches. Store appearance in the app profile.
  const themePath = path.join(app.getPath('userData'), 'project-home-theme');
  ipcMain.handle('air-home-theme', (event, theme) => {
    if (event.sender !== window.webContents || event.senderFrame !== window.webContents.mainFrame ||
        new URL(event.senderFrame.url).origin !== origin) throw new Error('Invalid editor frame');
    if (theme === undefined) {
      try {
        return fs.readFileSync(themePath, 'utf8') === 'graphite' ? 'graphite' : 'porcelain';
      } catch (error) {
        if (error.code !== 'ENOENT') throw error;
        return 'porcelain';
      }
    }
    if (theme !== 'porcelain' && theme !== 'graphite') throw new Error('Invalid home theme');
    const temp = themePath + '.' + process.pid;
    fs.writeFileSync(temp, theme);
    fs.renameSync(temp, themePath);
    return theme;
  });
  addMcpMenu(origin);
  const updater = require('./update-controller.cjs').createUpdater(window);
  ipcMain.handle('air-update', (event, action) => {
    if (event.sender !== window.webContents || event.senderFrame !== window.webContents.mainFrame ||
        new URL(event.senderFrame.url).origin !== origin || action === 'init') throw new Error('Invalid update request');
    return updater.invoke(action);
  });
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
  void updater.invoke('init');
}

function start() {
  session.defaultSession.setPermissionRequestHandler((_contents, _permission, done) => done(false));
  const executable = process.platform === 'win32' ? 'air-eda.exe' : 'air-eda';
  child = spawn(path.join(process.resourcesPath, 'server', executable),
    ['--no-browser', '--exit-with-parent', '--desktop-analysis'], {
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
