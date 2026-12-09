const { app, dialog, shell } = require('electron');
const fs = require('node:fs/promises');
const path = require('node:path');
const { compare, packageName, findUpdate, download, verifyFile } = require('./updates.cjs');
const mac = require('./mac-installation.cjs');

function createUpdater(window) {
  const version = app.getVersion();
  const dir = app.getPath('userData');
  const prefs = path.join(dir, 'update-channel.json');
  const name = packageName(process.platform, process.arch);
  let channel = require('./package.json').releaseChannel || 'preview';
  let candidate, file, migration, busy = false, busyAction = null, progress = null, error = '', checked = false;
  const state = () => ({ version, channel, running: migration?.running || process.execPath, migration,
    available: candidate?.version, availableSize: candidate?.size, notes: candidate?.notes,
    ready: !!file, busy, busyAction, progress, checked, error });
  function notify() {
    if (!window.isDestroyed()) window.webContents.send('air-update-state', state());
  }
  async function check() {
    if (!name) throw new Error('この環境向けのインストーラーはありません。');
    const found = await findUpdate({ version, channel, name });
    if (found?.sha256 !== candidate?.sha256) { file = undefined; progress = null; }
    candidate = found;
    checked = true;
  }
  function home() {
    const url = new URL(window.webContents.getURL());
    if (url.pathname !== '/' || url.search) throw new Error('編集内容を保存してプロジェクトホームに戻ってください。');
  }
  async function confirm(message, detail, action) {
    const result = await dialog.showMessageBox(window, { type: 'question', message, detail,
      buttons: ['キャンセル', action], defaultId: 0, cancelId: 0 });
    return result.response === 1;
  }
  async function invoke(action) {
    if (action === 'status') return state();
    if (busy) return state();
    busy = true;
    busyAction = (action === 'stable' || action === 'preview') ? 'channel' : action;
    if (action === 'download') progress = { received: 0, total: candidate?.size || 0, percent: 0 };
    error = '';
    notify();
    try {
      if (action === 'init') {
        try {
          const saved = JSON.parse(await fs.readFile(prefs, 'utf8'));
          if (['stable','preview'].includes(saved)) channel = saved;
        } catch (e) { if (e.code !== 'ENOENT') throw e; }
        if (process.platform === 'darwin') migration = await mac.inspect(version, process.execPath);
        await check();
      } else if (action === 'stable' || action === 'preview') {
        await fs.writeFile(prefs + '.tmp', JSON.stringify(action));
        await fs.rename(prefs + '.tmp', prefs);
        channel = action; candidate = file = undefined; progress = null; checked = false;
        await check();
      } else if (action === 'check') {
        await check();
      } else if (action === 'download' && candidate) {
        file = await download(candidate, path.join(dir, 'updates'), fetch, next => {
          progress = next;
          notify();
        });
      } else if (action === 'install' && file && candidate) {
        home();
        if (await confirm('AIR-eda ' + candidate.version + ' に更新しますか？',
            'AIR-eda を終了し、検証済みのインストーラーを起動します。', '更新する')) {
          await verifyFile(file, candidate);
          home();
          const problem = await shell.openPath(file);
          if (problem) throw new Error(problem);
          app.quit();
        }
      } else if (action === 'migrate' && migration?.old.length) {
        home();
        if (await confirm('旧版を退避して起動先を統一しますか？', migration.old.join('\n') +
            '\n→ ' + mac.canonical, '退避する')) {
          await mac.retire(version, process.execPath);
          migration = await mac.inspect(version, process.execPath);
        }
      } else if (action === 'canonical' && migration && migration.running !== mac.canonical) {
        home();
        const installedVersion = await mac.info(mac.canonical);
        if (!installedVersion || compare(installedVersion, version) < 0) throw new Error('新しいPKGを先にインストールしてください。');
        // Relaunch only after this app and its local server have released their locks.
        app.relaunch({ execPath: path.join(mac.canonical, 'Contents/MacOS/AIR-eda'), args: [] });
        app.quit();
      }
    } catch (cause) { error = cause.message; }
    finally {
      busy = false;
      busyAction = null;
      if (!file) progress = null;
      notify();
    }
    return state();
  }
  return { invoke };
}
module.exports = { createUpdater };
