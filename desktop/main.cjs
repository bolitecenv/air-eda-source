const { app, BrowserWindow, clipboard, dialog, ipcMain, Menu, screen, session, shell } = require('electron');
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
let pendingZipPath = null;

// The local server port can change on every launch, so localStorage alone
// cannot carry the user's display language across desktop sessions.
const languagePath = path.join(app.getPath('userData'), 'display-language');
const menuCatalog = require('./menus.json');
const supportsLanguage = value => typeof value === 'string' && Object.hasOwn(menuCatalog, value);
let displayLanguage;
try {
  const value = fs.readFileSync(languagePath, 'utf8');
  if (supportsLanguage(value)) displayLanguage = value;
} catch { /* First launch uses the editor preference. */ }

function menuText(key) {
  const locale = app.getLocale();
  const system = locale.startsWith('ja') ? 'ja' : /^zh-(TW|HK|MO|Hant)/i.test(locale) ? 'zh-TW'
    : locale.startsWith('zh') ? 'zh-CN' : 'en';
  return menuCatalog[displayLanguage ?? system][key];
}

function fail(message) {
  if (quitting) return;
  quitting = true;
  dialog.showErrorBox('AIR-eda', message);
  app.quit();
}

function windowStatePath() {
  return path.join(app.getPath('userData'), 'window-state.json');
}

function activeServerPath() {
  return path.join(app.getPath('userData'), 'active-server.json');
}

function writeActiveServer(origin, pid) {
  try {
    const target = activeServerPath();
    fs.mkdirSync(path.dirname(target), { recursive: true });
    const temp = `${target}.${process.pid}`;
    fs.writeFileSync(temp, JSON.stringify({ origin, pid, version: app.getVersion(), updated_at: Date.now() }) + '\n');
    fs.renameSync(temp, target);
  } catch {
    // Non-fatal: MCP still falls back to AIR_EDA_API_BASE.
  }
}

function clearActiveServer(pid) {
  try {
    const target = activeServerPath();
    const raw = JSON.parse(fs.readFileSync(target, 'utf8'));
    if (!pid || raw.pid === pid) fs.unlinkSync(target);
  } catch {
    // Already removed or never created.
  }
}

function loadWindowState() {
  const defaults = { width: 1440, height: 900, maximized: false };
  try {
    const raw = JSON.parse(fs.readFileSync(windowStatePath(), 'utf8'));
    if (!raw || typeof raw !== 'object') return defaults;
    const width = Number.isFinite(raw.width) ? Math.max(800, Math.round(raw.width)) : defaults.width;
    const height = Number.isFinite(raw.height) ? Math.max(550, Math.round(raw.height)) : defaults.height;
    const state = { width, height, maximized: raw.maximized === true };
    if (Number.isFinite(raw.x) && Number.isFinite(raw.y)) {
      const x = Math.round(raw.x);
      const y = Math.round(raw.y);
      const visibleOnAnyDisplay = screen.getAllDisplays().some(({ workArea }) =>
        x + 80 > workArea.x && x < workArea.x + workArea.width - 80 &&
        y + 40 > workArea.y && y < workArea.y + workArea.height - 40
      );
      if (visibleOnAnyDisplay) {
        state.x = x;
        state.y = y;
      }
    }
    return state;
  } catch {
    return defaults;
  }
}

function attachWindowStatePersistence(window) {
  let timer;
  const save = () => {
    if (window.isDestroyed()) return;
    const maximized = window.isMaximized();
    const bounds = maximized ? window.getNormalBounds() : window.getBounds();
    const payload = JSON.stringify({
      x: bounds.x,
      y: bounds.y,
      width: bounds.width,
      height: bounds.height,
      maximized,
    });
    try {
      const target = windowStatePath();
      const temp = target + '.' + process.pid;
      fs.writeFileSync(temp, payload);
      fs.renameSync(temp, target);
    } catch {
      // Non-fatal: window still functions without persisted bounds.
    }
  };
  const schedule = () => {
    clearTimeout(timer);
    timer = setTimeout(save, 300);
  };
  window.on('resize', schedule);
  window.on('move', schedule);
  window.on('maximize', schedule);
  window.on('unmaximize', schedule);
  window.on('close', () => {
    clearTimeout(timer);
    save();
  });
}

function readHomeTheme() {
  const themePath = path.join(app.getPath('userData'), 'project-home-theme');
  try {
    return fs.readFileSync(themePath, 'utf8') === 'graphite' ? 'graphite' : 'porcelain';
  } catch {
    return 'porcelain';
  }
}

function titleBarOverlayForTheme(theme) {
  if (process.platform === 'darwin') return true;
  return theme === 'graphite'
    ? { color: '#292c2e', symbolColor: '#f3f2ee', height: 36 }
    : { color: '#eef1ee', symbolColor: '#202b27', height: 36 };
}

function deliverZipFile(window, filePath) {
  if (!window || window.isDestroyed() || !filePath) return;
  if (!filePath.toLowerCase().endsWith('.zip')) return;
  try {
    const stat = fs.statSync(filePath);
    if (!stat.isFile() || stat.size > 64 * 1024 * 1024) return;
    const bytes = fs.readFileSync(filePath);
    window.webContents.send('air-open-zip', {
      name: path.basename(filePath),
      bytes: new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.byteLength),
    });
  } catch {
    // Ignore unreadable files.
  }
}

function buildAppMenu(origin, window) {
  const command = process.execPath;
  const args = [path.join(process.resourcesPath, 'mcp', 'dist', 'index.js')];
  const env = {
    ELECTRON_RUN_AS_NODE: '1',
    AIR_EDA_API_BASE: origin,
    AIR_EDA_DESKTOP_STATE: activeServerPath(),
  };
  const config = { mcpServers: { 'air-eda-local': { command, args, env } } };
  const toml = [
    '[mcp_servers.air-eda-local]',
    `command = ${JSON.stringify(command)}`,
    `args = ${JSON.stringify(args)}`,
    '[mcp_servers.air-eda-local.env]',
    ...Object.entries(env).map(([key, value]) => `${key} = ${JSON.stringify(value)}`),
  ].join('\n');
  const sendAction = (action) => {
    if (!window.isDestroyed()) window.webContents.send('air-menu-action', action);
  };
  const sendToast = (message) => {
    if (!window.isDestroyed()) window.webContents.send('air-desktop-toast', message);
  };
  const openUpdateDialog = () => {
    if (!window.isDestroyed()) window.webContents.send('air-update-open');
  };
  const openZipDialog = async () => {
    if (window.isDestroyed()) return;
    const result = await dialog.showOpenDialog(window, {
      title: menuText('menu.open_project_zip'),
      properties: ['openFile'],
      filters: [{ name: 'AIR-eda ZIP', extensions: ['zip'] }],
    });
    if (!result.canceled && result.filePaths[0]) {
      deliverZipFile(window, result.filePaths[0]);
    }
  };
  const openFolderDialog = async () => {
    if (window.isDestroyed()) return;
    const result = await dialog.showOpenDialog(window, {
      title: menuText('menu.open_project_folder'),
      properties: ['openDirectory'],
    });
    if (!result.canceled && result.filePaths[0]) {
      window.webContents.send('air-open-folder', result.filePaths[0]);
    }
  };

  // Electron localizes role-only items to the OS. Explicit captions keep
  // their native shortcuts and actions while following the editor locale.
  const roleLabels = {
    services: menuText('menu.services'), hide: menuText('menu.hide_air_eda'),
    hideOthers: menuText('menu.hide_others'), unhide: menuText('menu.show_all'),
    quit: menuText('menu.quit_air_eda'), close: menuText('menu.close'),
    undo: menuText('menu.undo'), redo: menuText('menu.redo'), cut: menuText('menu.cut'),
    copy: menuText('menu.copy'), paste: menuText('menu.paste'), delete: menuText('menu.delete'),
    selectAll: menuText('menu.select_all'), togglefullscreen: menuText('menu.toggle_full_screen'),
    reload: menuText('menu.reload'), forceReload: menuText('menu.force_reload'),
    toggleDevTools: menuText('menu.toggle_developer_tools'),
    minimize: menuText('menu.minimize'), zoom: menuText('menu.zoom'), front: menuText('menu.bring_all_to_front'),
  };
  const template = [];
  if (process.platform === 'darwin') {
    template.push({
      label: app.name,
      submenu: [
        { label: menuText('menu.about_air_eda_check_for_updates'), click: openUpdateDialog },
        { type: 'separator' },
        { role: 'services' },
        { type: 'separator' },
        { role: 'hide' },
        { role: 'hideOthers' },
        { role: 'unhide' },
        { type: 'separator' },
        { role: 'quit' },
      ],
    });
  }
  template.push({
    label: menuText('menu.file'),
    submenu: [
      { label: menuText('menu.new_project'), accelerator: 'CmdOrCtrl+N', click: () => sendAction('new-project') },
      { label: menuText('menu.switch_project'), accelerator: 'CmdOrCtrl+O', click: () => sendAction('open-project') },
      { label: menuText('menu.open_project_folder_2'), accelerator: 'CmdOrCtrl+Alt+O', click: () => { void openFolderDialog(); } },
      { label: menuText('menu.open_project_zip_2'), accelerator: 'CmdOrCtrl+Shift+O', click: () => { void openZipDialog(); } },
      { type: 'separator' },
      { label: menuText('menu.project_home'), click: () => sendAction('go-home') },
      { type: 'separator' },
      { role: process.platform === 'darwin' ? 'close' : 'quit' },
    ],
  });
  template.push({
    label: menuText('menu.edit'),
    submenu: [
      { role: 'undo' },
      { role: 'redo' },
      { type: 'separator' },
      { role: 'cut' },
      { role: 'copy' },
      { role: 'paste' },
      { role: 'delete' },
      { role: 'selectAll' },
    ],
  });
  template.push({
    label: menuText('menu.view'),
    submenu: [
      { label: menuText('menu.zoom_in'), accelerator: 'CmdOrCtrl+Plus', click: () => sendAction('zoom-in') },
      { label: menuText('menu.zoom_out'), accelerator: 'CmdOrCtrl+-', click: () => sendAction('zoom-out') },
      { label: menuText('menu.fit_to_window'), accelerator: 'CmdOrCtrl+0', click: () => sendAction('zoom-fit') },
      { type: 'separator' },
      { role: 'togglefullscreen' },
      ...(process.env.AIR_EDA_DEVTOOLS === '1' ? [
        { type: 'separator' },
        { role: 'reload' },
        { role: 'forceReload' },
        { role: 'toggleDevTools' },
      ] : []),
    ],
  });
  template.push({
    label: menuText('menu.window'),
    submenu: [
      { role: 'minimize' },
      { role: 'zoom' },
      ...(process.platform === 'darwin' ? [{ type: 'separator' }, { role: 'front' }] : [{ role: 'close' }]),
    ],
  });
  template.push({
    label: 'MCP',
    submenu: [
      {
        id: 'copy-mcp-json',
        label: menuText('menu.copy_connection_settings_json'),
        click: () => {
          clipboard.writeText(JSON.stringify(config, null, 2));
          sendToast(menuText('menu.copied_mcp_connection_settings_json'));
        },
      },
      {
        id: 'copy-mcp-toml',
        label: menuText('menu.copy_codex_settings_toml'),
        click: () => {
          clipboard.writeText(toml);
          sendToast(menuText('menu.copied_codex_mcp_settings_toml'));
        },
      },
    ],
  });
  if (process.platform !== 'darwin') {
    template.push({
      label: menuText('menu.help'),
      submenu: [
        { label: menuText('menu.about_air_eda_check_for_updates'), click: openUpdateDialog },
      ],
    });
  }
  for (const group of template) {
    for (const item of group.submenu) {
      if (item.role && roleLabels[item.role]) item.label = roleLabels[item.role];
    }
  }
  Menu.setApplicationMenu(Menu.buildFromTemplate(template));
}

async function openEditor(origin) {
  const savedBounds = loadWindowState();
  const initialTheme = readHomeTheme();
  const window = new BrowserWindow({
    width: savedBounds.width,
    height: savedBounds.height,
    x: savedBounds.x,
    y: savedBounds.y,
    minWidth: 800,
    minHeight: 550,
    title: 'AIR-eda',
    show: false,
    titleBarStyle: 'hidden',
    titleBarOverlay: titleBarOverlayForTheme(initialTheme),
    webPreferences: { preload: path.join(__dirname, 'preload.cjs'), sandbox: true, contextIsolation: true, nodeIntegration: false },
  });
  editor = window;
  attachWindowStatePersistence(window);

  const override = process.env.AIR_EDA_TEST_CLOUD_ORIGIN;
  const cloud = override && /^http:\/\/127\.0\.0\.1:\d+$/.test(override) ? override : 'https://air-eda.bolitec.online';
  const workspace = createCloudWorkspace({ local: origin, cloud, directory: app.getPath('userData'),
    openBrowser: url => shell.openExternal(url) });
  ipcMain.handle('air-local-kicad-model', (event, file, digest, size) => {
    if (event.sender !== window.webContents || event.senderFrame !== window.webContents.mainFrame ||
        new URL(event.senderFrame.url).origin !== origin) throw new Error('Invalid editor frame');
    return require('./kicad-models.cjs').localStep(file, digest, size);
  });
  ipcMain.handle('air-workspace', async (event, action, id, teamId) => {
    if (event.sender !== window.webContents || event.senderFrame !== window.webContents.mainFrame ||
        new URL(event.senderFrame.url).origin !== origin) throw new Error('Invalid editor frame');
    const result = await workspace(action, id, teamId);
    if (action === 'login' && !window.isDestroyed()) {
      if (window.isMinimized()) window.restore();
      window.show();
      window.focus();
      if (process.platform === 'darwin') app.focus({ steal: true });
    }
    return result;
  });
  // The loopback port can change between launches. Store appearance in the app profile.
  const themePath = path.join(app.getPath('userData'), 'project-home-theme');
  ipcMain.handle('air-home-theme', (event, theme) => {
    if (event.sender !== window.webContents || event.senderFrame !== window.webContents.mainFrame ||
        new URL(event.senderFrame.url).origin !== origin) throw new Error('Invalid editor frame');
    if (theme === undefined) {
      return readHomeTheme();
    }
    if (theme !== 'porcelain' && theme !== 'graphite') throw new Error('Invalid home theme');
    const temp = themePath + '.' + process.pid;
    fs.writeFileSync(temp, theme);
    fs.renameSync(temp, themePath);
    if (process.platform !== 'darwin' && typeof window.setTitleBarOverlay === 'function') {
      window.setTitleBarOverlay(titleBarOverlayForTheme(theme));
    }
    window.webContents.send('air-home-theme-changed', theme);
    return theme;
  });
  buildAppMenu(origin, window);
  ipcMain.handle('air-display-language', (event, value) => {
    if (event.sender !== window.webContents || event.senderFrame !== window.webContents.mainFrame ||
        new URL(event.senderFrame.url).origin !== origin) throw new Error('Invalid editor frame');
    if (value === undefined) return displayLanguage;
    if (!supportsLanguage(value)) throw new Error('Invalid display language');
    if (value === displayLanguage) return value;
    displayLanguage = value;
    buildAppMenu(origin, window);
    const temp = languagePath + '.' + process.pid;
    fs.writeFileSync(temp, value);
    fs.renameSync(temp, languagePath);
    return value;
  });
  const updater = require('./update-controller.cjs').createUpdater(window);
  ipcMain.handle('air-update', (event, action) => {
    if (event.sender !== window.webContents || event.senderFrame !== window.webContents.mainFrame ||
        new URL(event.senderFrame.url).origin !== origin || action === 'init') throw new Error('Invalid update request');
    return updater.invoke(action);
  });
  ipcMain.handle('air-save-zip', async (event, filename, bytes) => {
    if (event.sender !== window.webContents || event.senderFrame !== window.webContents.mainFrame ||
        new URL(event.senderFrame.url).origin !== origin) throw new Error('Invalid editor frame');
    const safeName = path.basename(String(filename || 'project.air-eda.zip'));
    const result = await dialog.showSaveDialog(window, {
      title: menuText('menu.export_project_zip'),
      defaultPath: safeName,
      filters: [{ name: 'AIR-eda ZIP', extensions: ['zip'] }],
    });
    if (result.canceled || !result.filePath) return { saved: false };
    const buffer = Buffer.from(bytes);
    const temp = result.filePath + '.' + process.pid;
    fs.writeFileSync(temp, buffer);
    fs.renameSync(temp, result.filePath);
    return { saved: true, path: result.filePath };
  });
  ipcMain.handle('air-pick-folder', async (event, options) => {
    if (event.sender !== window.webContents || event.senderFrame !== window.webContents.mainFrame ||
        new URL(event.senderFrame.url).origin !== origin) throw new Error('Invalid editor frame');
    const create = Boolean(options && options.create);
    const properties = create ? ['openDirectory', 'createDirectory'] : ['openDirectory'];
    const result = await dialog.showOpenDialog(window, {
      title: (options && options.title) || (create
        ? (menuText('menu.choose_project_folder'))
        : (menuText('menu.open_project_folder'))),
      properties,
    });
    if (result.canceled || !result.filePaths[0]) return null;
    return result.filePaths[0];
  });
  ipcMain.handle('air-reveal-path', async (event, targetPath) => {
    if (event.sender !== window.webContents || event.senderFrame !== window.webContents.mainFrame ||
        new URL(event.senderFrame.url).origin !== origin) throw new Error('Invalid editor frame');
    const resolved = path.resolve(String(targetPath || ''));
    if (!fs.existsSync(resolved)) throw new Error('Folder not found');
    const err = await shell.openPath(resolved);
    if (err) throw new Error(err);
    return true;
  });
  window.webContents.on('will-navigate', (event, url) => {
    if (new URL(url).origin !== origin) event.preventDefault();
  });
  window.webContents.setWindowOpenHandler(({ url }) => {
    if (new URL(url).protocol === 'https:' || /^airbase:\/\/eda\/\?folder=[^&]+$/.test(url)) {
      shell.openExternal(url).catch(console.error);
    }
    return { action: 'deny' };
  });
  window.on('closed', () => { editor = undefined; });
  await window.loadURL(origin);
  if (savedBounds.maximized) window.maximize();
  window.show();
  if (pendingZipPath) {
    const fileToOpen = pendingZipPath;
    pendingZipPath = null;
    deliverZipFile(window, fileToOpen);
  }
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
    clearActiveServer(child?.pid);
    if (!quitting) {
      const headline = started
        ? (menuText('menu.the_local_server_stopped_please_restart_air'))
        : (menuText('menu.could_not_start_air_eda_if_another'));
      fail(headline + (details ? '\n\n' + details.trim() : ''));
    }
  });
  // Trust the address only after our own child has bound its socket.
  createInterface({ input: child.stdout }).on('line', line => {
    const match = /^AIR-eda: (http:\/\/127\.0\.0\.1:\d+)\/$/.exec(line);
    if (match && !started && !quitting) {
      started = true;
      writeActiveServer(match[1], child.pid);
      openEditor(match[1]).catch(error => fail(error.message));
    }
  });
}

app.on('open-file', (event, filePath) => {
  event.preventDefault();
  if (editor && !editor.isDestroyed()) {
    deliverZipFile(editor, filePath);
  } else {
    pendingZipPath = filePath;
  }
});

if (app.requestSingleInstanceLock()) {
  app.on('second-instance', (_event, argv) => {
    const zipArg = argv.find(arg => arg.toLowerCase().endsWith('.zip') && fs.existsSync(arg));
    if (editor && !editor.isDestroyed()) {
      if (editor.isMinimized()) editor.restore();
      editor.show();
      editor.focus();
      if (zipArg) deliverZipFile(editor, zipArg);
    } else if (zipArg) {
      pendingZipPath = zipArg;
    }
  });
  app.on('activate', () => {
    if (editor && !editor.isDestroyed()) {
      if (editor.isMinimized()) editor.restore();
      editor.show();
      editor.focus();
    }
  });
  app.on('window-all-closed', () => app.quit());
  app.on('before-quit', () => { quitting = true; });
  app.on('will-quit', () => {
    clearActiveServer(child?.pid);
    child?.stdin.end();
    if (process.platform === 'darwin') {
      // Guard against macOS Keychain / safeStorage IPC keeping the Electron
      // process alive after all windows and the local server have shut down.
      const finish = () => app.exit(0);
      if (child && child.exitCode === null) {
        child.once('exit', () => setTimeout(finish, 150).unref());
        setTimeout(finish, 3000).unref();
      } else {
        setTimeout(finish, 150).unref();
      }
    }
  });
  app.whenReady().then(start).catch(error => fail(error.message));
} else {
  app.quit();
}
