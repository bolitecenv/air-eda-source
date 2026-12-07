const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const { execFile } = require('node:child_process');
const exec = require('node:util').promisify(execFile);
const { compare } = require('./updates.cjs');

const canonical = '/Applications/AIR-eda.app';
const id = 'online.bolitec.air-eda.desktop';
const registry = '/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister';
async function info(bundle) {
  try {
    const plist = path.join(bundle, 'Contents/Info.plist');
    const { stdout } = await exec('/usr/bin/plutil', ['-convert', 'json', '-o', '-', plist]);
    const metadata = JSON.parse(stdout);
    if (metadata.CFBundleIdentifier === id) return metadata.CFBundleShortVersionString;
  } catch { /* Unreadable and unrelated bundles are not migration targets. */ }
}
async function inspect(version, executable, userApps = path.join(os.homedir(), 'Applications')) {
  const running = path.resolve(executable, '../../..');
  const installed = await info(canonical);
  const old = [];
  if (running === canonical) {
    const entries = await fs.readdir(userApps, { withFileTypes: true }).catch(e => {
      if (e.code === 'ENOENT') return []; throw e;
    });
    for (const entry of entries) {
      if (!entry.isDirectory() || !entry.name.endsWith('.app')) continue;
      const bundle = path.join(userApps, entry.name);
      const other = await info(bundle);
      if (other && /^\d{1,9}\.\d{1,9}\.\d{1,9}$/.test(other) && compare(other, version) < 0) old.push(bundle);
    }
  }
  return { running, canonical, installed, old };
}
async function retire(version, executable) {
  const { old } = await inspect(version, executable);
  const backup = path.join(os.homedir(), 'Library/Application Support/AIR-eda Desktop/Previous applications');
  await fs.mkdir(backup, { recursive: true });
  for (const bundle of old) {
    const group = await fs.mkdtemp(path.join(backup, 'migration-'));
    const saved = path.join(group, path.basename(bundle) + '.backup');
    await exec(registry, ['-u', bundle]).catch(() => {});
    await fs.rename(bundle, saved);
    try { await fs.symlink(canonical, bundle); }
    catch (error) { await fs.rename(saved, bundle); throw error; }
  }
  await exec(registry, ['-f', canonical]);
  return backup;
}
module.exports = { inspect, retire, canonical, info };
