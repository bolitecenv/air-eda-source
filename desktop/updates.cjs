const fs = require('node:fs/promises');
const { createReadStream, createWriteStream } = require('node:fs');
const path = require('node:path');
const { createHash } = require('node:crypto');
const { Transform } = require('node:stream');
const { pipeline } = require('node:stream/promises');

const repo = 'bolitecenv/air-eda-source';
const endpoint = 'https://api.github.com/repos/' + repo + '/releases';
const maxBytes = 1024 ** 3;
const versionPattern = /^(0|[1-9]\d{0,8})\.(0|[1-9]\d{0,8})\.(0|[1-9]\d{0,8})$/;

function compare(a, b) {
  if (!versionPattern.test(a) || !versionPattern.test(b)) throw new Error('バージョン番号が無効です。');
  const right = b.split('.').map(Number);
  return a.split('.').map((v, i) => Number(v) - right[i]).find(n => n !== 0) || 0;
}
function packageName(platform, arch) {
  const system = { darwin: 'macos', win32: 'windows', linux: 'linux' }[platform];
  const ext = { darwin: 'pkg', win32: 'exe', linux: 'deb' }[platform];
  if (!system || !(arch === 'x64' || (platform === 'darwin' && arch === 'arm64'))) return null;
  return 'air-eda-desktop-' + system + '-' + arch + '.' + ext;
}
async function findUpdate({ version, channel, name, request = fetch }) {
  let best;
  for (let page = 1; ; page++) {
    const response = await request(endpoint + '?per_page=100&page=' + page, {
      headers: { accept: 'application/vnd.github+json' }, redirect: 'error', signal: AbortSignal.timeout(20000),
    });
    if (!response.ok) throw new Error('GitHub Releases を確認できませんでした (HTTP ' + response.status + ')。');
    const releases = await response.json();
    for (const release of releases) {
      const v = release.tag_name?.slice(1);
      if (release.draft || (release.prerelease && channel !== 'preview') || !release.tag_name?.startsWith('v') ||
          !versionPattern.test(v) || compare(v, best?.version || version) <= 0) continue;
      const asset = release.assets.find(a => a.name === name && a.state === 'uploaded');
      if (!asset) continue;
      if (!/^sha256:[a-f0-9]{64}$/.test(asset.digest) || !Number.isSafeInteger(asset.size) ||
          asset.size <= 0 || asset.size > maxBytes) throw new Error('更新ファイルの検証情報が無効です。');
      best = { version: v, notes: (release.body || '').slice(0, 8000), name,
        size: asset.size, sha256: asset.digest.slice(7),
        url: 'https://github.com/' + repo + '/releases/download/v' + v + '/' + name };
    }
    if (releases.length < 100) return best;
  }
}
async function verifyFile(file, update) {
  const hash = createHash('sha256');
  if ((await fs.stat(file)).size !== update.size) throw new Error('更新ファイルのサイズが一致しません。');
  for await (const bytes of createReadStream(file)) hash.update(bytes);
  if (hash.digest('hex') !== update.sha256) throw new Error('更新ファイルのSHA-256が一致しません。');
}
async function download(update, cache, request = fetch, onProgress) {
  await fs.mkdir(cache, { recursive: true, mode: 0o700 });
  const file = path.join(cache, update.sha256 + '-' + update.name);
  try {
    await verifyFile(file, update);
    onProgress?.({ received: update.size, total: update.size, percent: 100 });
    return file;
  } catch (error) {
    if (error.code !== 'ENOENT') await fs.rm(file, { force: true });
  }
  const dir = await fs.mkdtemp(path.join(cache, 'download-'));
  const temp = path.join(dir, 'installer');
  try {
    const response = await request(update.url, { signal: AbortSignal.timeout(600000) });
    if (!response.ok || !response.body) throw new Error('インストーラーを取得できませんでした。');
    let size = 0;
    let lastPercent = -1;
    const emit = () => {
      if (!onProgress) return;
      const percent = update.size > 0 ? Math.min(100, Math.round((size / update.size) * 100)) : 0;
      if (percent !== lastPercent) {
        lastPercent = percent;
        onProgress({ received: size, total: update.size, percent });
      }
    };
    emit();
    const limit = new Transform({ transform(chunk, encoding, next) {
      size += chunk.length;
      if (size > update.size) {
        next(new Error('更新ファイルのサイズを超えました。'));
        return;
      }
      emit();
      next(null, chunk);
    } });
    await pipeline(response.body, limit, createWriteStream(temp, { flags: 'wx', mode: 0o600 }));
    await verifyFile(temp, update);
    await fs.rename(temp, file);
    onProgress?.({ received: update.size, total: update.size, percent: 100 });
    return file;
  } finally { await fs.rm(dir, { recursive: true, force: true }); }
}
module.exports = { compare, packageName, findUpdate, download, verifyFile };
