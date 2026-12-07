const { randomUUID } = require('node:crypto');
const fs = require('node:fs/promises');
const path = require('node:path');
const { checked, signIn } = require('./cloud-auth.cjs');

function createCloudWorkspace({ local, cloud, directory, openBrowser }) {
  const index = path.join(directory, 'project-cloud-links.json');
  let session;
  let busy = false;
  const projectPath = id => '/api/v1/projects/' + encodeURIComponent(id);
  async function request(origin, route, options = {}) {
    const response = await fetch(origin + route, { ...options, redirect: 'error', signal: AbortSignal.timeout(90000),
      headers: { ...options.headers, ...(origin === cloud ? { authorization: 'Bearer ' + session.token } : {}) } });
    if (origin === cloud && response.status === 401) {
      session = undefined;
      throw new Error('クラウドへの接続期限が切れました。もう一度接続してください。');
    }
    return checked(response);
  }
  async function invoke(action, id) {
    if (action === 'login') session = await signIn(cloud, openBrowser);
    if (action === 'logout') session = undefined;
    let all;
    try { all = JSON.parse(await fs.readFile(index, 'utf8')); }
    catch (e) { if (e.code !== 'ENOENT') throw e; all = {}; }
    const key = JSON.stringify([cloud, session?.account, process.env.AIR_EDA_DATA_DIR || '']);
    const entries = new Map(all[key] || []);
    async function save(id, entry) {
      entries.set(id, entry);
      all[key] = [...entries];
      const tmp = index + '.tmp';
      await fs.writeFile(tmp, JSON.stringify(all), { mode: 0o600 });
      await fs.rename(tmp, index);
    }
    const status = () => ({ connected: !!session, origin: cloud, links: Object.fromEntries(entries) });
    if (['status', 'login', 'logout'].includes(action)) return status();
    if (!session) throw new Error('AIR-eda Web に接続してください。');
    if (action === 'mine' || action === 'public') {
      return (await request(cloud, '/api/v1/projects?scope=' + action)).json();
    }
    if (typeof id !== 'string' || !id || id.length > 200 || /[\\/\u0000-\u001f]/.test(id) || ['.', '..'].includes(id)) throw new Error('プロジェクト ID が無効です。');
    const webUrl = remote => cloud + '/?project=' + encodeURIComponent(remote);
    if (action === 'web') { await openBrowser(webUrl(id)); return; }
    const currentHash = async (origin, id) => {
      const { current_hash } = await (await request(origin, projectPath(id) + '/versions')).json();
      if (!current_hash) throw new Error('設計のバージョンを確認できません。');
      return current_hash;
    };
    const read = async (origin, id) => {
      const hash = await currentHash(origin, id);
      const res = await request(origin, projectPath(id) + '/download');
      if (Number(res.headers.get('content-length')) > 64 * 1024 * 1024) throw new Error('64 MiB を超えるプロジェクトです。');
      const bytes = await res.arrayBuffer();
      const actual = res.headers.get('etag')?.replace(/^"|"$/g, '') || await currentHash(origin, id);
      if (bytes.byteLength > 64 * 1024 * 1024 || actual !== hash) throw new Error('転送中に設計が変わったか、上限サイズを超えました。');
      return { bytes, hash };
    };
    const send = async (origin, id, bytes, expected, visibility) => {
      const route = expected ? projectPath(id) + '/transfer' :
        '/api/v1/projects/import?' + new URLSearchParams({ project_id: id, visibility });
      const result = await (await request(origin, route, { method: expected ? 'PUT' : 'POST', body: bytes,
        headers: { 'content-type': 'application/zip', ...(expected ? { 'if-match': '"' + expected + '"' } : {}) } })).json();
      if (expected) return result.version.content_hash;
      if (result.current_hash) return result.current_hash;
      // Older services return only the import id. The immutable first
      // checkpoint identifies what was uploaded, even if the Web editor is already editing.
      const versions = await (await request(origin, projectPath(id) + '/versions')).json();
      const first = versions.versions.find(v => v.version === 1);
      if (!first) throw new Error('取り込んだ版を確認できませんでした。');
      return first.content_hash;
    };
    if (action === 'copy' || action === 'checkout') {
      const list = await (await request(cloud, '/api/v1/projects?scope=' + (action === 'copy' ? 'public' : 'mine'))).json();
      const source = list.find(project => project.id === id);
      if (!source) throw new Error('このプロジェクトは利用できません。');
      const remote = await read(cloud, id);
      const localId = randomUUID();
      const localHash = await send(local, localId, remote.bytes, null, 'private');
      await save(localId, { remote: id, author: source.owner_name, fork: action === 'copy',
        remoteHash: remote.hash, localHash });
      return { id: localId };
    }
    const link = entries.get(id);
    if (action === 'pull') {
      if (!link) throw new Error('クラウド保存先がありません。');
      const remote = await read(cloud, link.remote);
      const localHash = await send(local, id, remote.bytes, link.localHash);
      await save(id, { ...link, remoteHash: remote.hash, localHash });
      return status();
    }
    if (action === 'push' || action === 'publish') {
      const publishing = action === 'publish';
      const existing = !publishing && link && !link.fork ? link : null;
      const remoteId = existing?.remote || randomUUID();
      const snapshot = await read(local, id);
      const remoteHash = await send(cloud, remoteId, snapshot.bytes, existing?.remoteHash, publishing ? 'public' : 'private');
      if (!publishing) await save(id, { remote: remoteId, fork: false, localHash: snapshot.hash, remoteHash,
        source: link?.fork ? { remote: link.remote, author: link.author } : link?.source });
      return { url: webUrl(remoteId) };
    }
    throw new Error('Unknown desktop action');
  }
  return async (action, id) => {
    if (['status', 'mine', 'public'].includes(action)) return invoke(action, id);
    if (busy) throw new Error('実行中の操作が終わってから再度お試しください。');
    busy = true;
    try { return await invoke(action, id); } finally { busy = false; }
  };
}
module.exports = { createCloudWorkspace };
