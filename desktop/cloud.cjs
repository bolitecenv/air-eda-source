const { randomUUID } = require('node:crypto');
const fs = require('node:fs/promises');
const path = require('node:path');
const { checked, fetchIdentity, resolveDisplayName, signIn } = require('./cloud-auth.cjs');

async function getSafeStorage() {
  // Unsigned macOS builds (Electron 45 preview installers) block the main
  // process on macOS Keychain access and hang shutdown when safeStorage is
  // touched. Use strict 0600 file storage in the private userData dir on macOS.
  if (process.platform === 'darwin') return null;
  try {
    const { safeStorage } = require('electron');
    if (!safeStorage) return null;
    const available = typeof safeStorage.isAsyncEncryptionAvailable === 'function'
      ? await safeStorage.isAsyncEncryptionAvailable()
      : Boolean(safeStorage.isEncryptionAvailable?.());
    return available ? safeStorage : null;
  } catch {
    return null;
  }
}

function createCloudWorkspace({ local, cloud, directory, openBrowser }) {
  const index = path.join(directory, 'project-cloud-links.json');
  const sessionFile = path.join(directory, 'cloud-session.enc');
  const plainSessionFile = path.join(directory, 'cloud-session.json');
  let session;
  let sessionLoaded = false;
  let identityCheckedToken = null;
  let busy = false;
  const projectPath = id => '/api/v1/projects/' + encodeURIComponent(id);

  function adoptParsedSession(parsed) {
    if (parsed && parsed.cloud === cloud && typeof parsed.token === 'string' && parsed.token && typeof parsed.account === 'string') {
      const displayName = typeof parsed.displayName === 'string' && parsed.displayName.trim()
        ? parsed.displayName.trim()
        : parsed.account;
      session = { token: parsed.token, account: parsed.account, displayName, client: parsed.client || '' };
      return true;
    }
    return false;
  }

  async function loadSession() {
    if (sessionLoaded) return;
    sessionLoaded = true;
    if (process.platform === 'darwin') {
      try {
        const raw = await fs.readFile(plainSessionFile, 'utf8');
        if (!adoptParsedSession(JSON.parse(raw))) {
          await fs.unlink(plainSessionFile).catch(() => {});
        }
      } catch (e) {
        if (e.code !== 'ENOENT') {
          await fs.unlink(plainSessionFile).catch(() => {});
        }
      }
      return;
    }
    let encrypted;
    try {
      encrypted = await fs.readFile(sessionFile);
    } catch (e) {
      if (e.code !== 'ENOENT') {
        await fs.unlink(sessionFile).catch(() => {});
      }
      return;
    }
    const storage = await getSafeStorage();
    if (!storage) return;
    try {
      if (!adoptParsedSession(JSON.parse(storage.decryptString(encrypted)))) {
        await fs.unlink(sessionFile).catch(() => {});
      }
    } catch {
      await fs.unlink(sessionFile).catch(() => {});
    }
  }

  async function saveSession(next) {
    session = next;
    sessionLoaded = true;
    if (!next) {
      identityCheckedToken = null;
      await fs.unlink(sessionFile).catch(() => {});
      await fs.unlink(plainSessionFile).catch(() => {});
      return;
    }
    if (process.platform === 'darwin') {
      try {
        const tmp = plainSessionFile + '.tmp';
        await fs.writeFile(tmp, JSON.stringify({ ...next, cloud }), { mode: 0o600 });
        await fs.rename(tmp, plainSessionFile);
      } catch {
        // Fall back to in-memory session if profile write fails.
      }
      return;
    }
    const storage = await getSafeStorage();
    if (!storage) return;
    try {
      const payload = storage.encryptString(JSON.stringify({ ...next, cloud }));
      const tmp = sessionFile + '.tmp';
      await fs.writeFile(tmp, payload, { mode: 0o600 });
      await fs.rename(tmp, sessionFile);
    } catch {
      // Fall back to in-memory session if keychain write fails.
    }
  }

  async function refreshDisplayNameIfNeeded() {
    if (!session) return;
    if (session.displayName && session.displayName !== session.account) return;
    if (identityCheckedToken === session.token) return;
    identityCheckedToken = session.token;
    try {
      const identity = await fetchIdentity(cloud, session.token, 4000);
      const nextName = resolveDisplayName(identity, session.account);
      if (nextName && nextName !== session.displayName) {
        await saveSession({ ...session, displayName: nextName });
      }
    } catch (e) {
      if (e && e.status === 401) {
        await saveSession(undefined);
      }
    }
  }

  async function request(origin, route, options = {}) {
    await loadSession();
    const response = await fetch(origin + route, { ...options, redirect: 'error', signal: AbortSignal.timeout(90000),
      headers: { ...options.headers, ...(origin === cloud && session ? { authorization: 'Bearer ' + session.token } : {}) } });
    if (origin === cloud && response.status === 401) {
      await saveSession(undefined);
      throw new Error('ログインの有効期限が切れました。もう一度ログインしてください。');
    }
    return checked(response);
  }
  async function invoke(action, id, teamId) {
    await loadSession();
    const teamAction = ['push-team', 'team-projects', 'team-checkout', 'open-team-remote'].includes(action);
    if (teamAction && (typeof teamId !== 'string' || !teamId || teamId.length > 200))
      throw new Error('チームを選択してください。');
    const teamQuery = () => new URLSearchParams({ scope: 'team', team_id: teamId });
    if (action === 'login') await saveSession(await signIn(cloud, openBrowser));
    if (action === 'logout' && session) {
      const closing = session;
      await saveSession(undefined);
      await checked(await fetch(cloud + '/oauth/revoke', { method: 'POST', redirect: 'error',
        signal: AbortSignal.timeout(15000), body: new URLSearchParams({client_id: closing.client, token: closing.token}) })).catch(() => {});
    }
    // Read only the fixed catalog routes. Access decisions stay with the remote server.
    if (['part-list','part-detail','part-save','part-publish'].includes(action)) {
      if (!session) throw new Error('ログインしてください。');
      const base = '/api/v1/workspace/parts';
      if (action === 'part-list') {
        return (await request(cloud, base + (id ? '?' + new URLSearchParams({team_id:id}) : ''))).json();
      }
      if (action === 'part-detail') {
        if (!/^[a-f0-9]{64}$/.test(id?.entry) || !Number.isSafeInteger(id.version)) throw new Error('無効な部品版です。');
        return (await request(cloud, base + '/' + id.entry + '/' + id.version + (id.portable ? '?portable=true' : ''))).json();
      }
      return (await request(cloud, action === 'part-publish' ? base + '/publish' : base, {
        method:'POST', headers:{'content-type':'application/json'}, body:JSON.stringify(id),
      })).json();
    }
    if (action === 'library-models') return (await request(cloud, '/api/v1/library/models')).json();
    if (action === 'library-model-file') {
      if (typeof id !== 'string' || !/^[a-f0-9]{64}$/.test(id)) throw new Error('Invalid model ID');
      return (await request(cloud, '/api/v1/models3d/' + id)).arrayBuffer();
    }
    if (action === 'model-publish') {
      if (!session) throw new Error('クラウドへ公開するにはログインしてください。');
      if (typeof id !== 'string' || !/^[a-f0-9]{32}$/.test(id)) throw new Error('無効な3DモデルIDです。');
      const localRes = await (await request(local, '/api/v1/footprint-models/' + id)).json();
      const rec = localRes.contribution;
      if (!rec || !rec.footprint_name || !Array.isArray(rec.pads)) throw new Error('ローカルの3Dモデル情報を読み込めませんでした。');
      let stepBase64;
      if (rec.model?.model_id && /^[a-f0-9]{64}$/.test(rec.model.model_id)) {
        const buf = await (await request(local, '/api/v1/models3d/' + rec.model.model_id)).arrayBuffer();
        stepBase64 = Buffer.from(buf).toString('base64');
      }
      let expectedRevision;
      try {
        const remoteRes = await (await request(cloud, '/api/v1/footprint-models/' + id)).json();
        expectedRevision = remoteRes?.contribution?.sharing?.revision;
      } catch (e) {
        if (e.status !== 404) throw e;
      }
      const payload = {
        footprint_name: rec.footprint_name,
        pads: rec.pads,
        ...(stepBase64 ? { step_base64: stepBase64 } : {}),
        ...(rec.model?.offset ? { offset: rec.model.offset } : {}),
        ...(rec.model?.rotate ? { rotate: rec.model.rotate } : {}),
        ...(rec.declared_height ? { declared_height: rec.declared_height } : {}),
        ...(rec.license ? { license: rec.license } : {}),
        ...(rec.source ? { source: rec.source } : {}),
        ...(Number.isInteger(expectedRevision) ? { expected_revision: expectedRevision } : {}),
      };
      const published = await (await request(cloud, '/api/v1/footprint-models/publish', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify(payload),
      })).json();
      return {
        contribution_id: published.contribution?.ref || id,
        footprint_name: published.contribution?.footprint_name || rec.footprint_name,
        revision: published.contribution?.sharing?.revision ?? 1,
      };
    }
    if (action === 'model-sync-from-cloud') {
      if (!session) throw new Error('クラウドから同期するにはログインしてください。');
      const ids = [];
      if (typeof id === 'string' && id) {
        if (!/^[a-f0-9]{32}$/.test(id)) throw new Error('無効な3DモデルIDです。');
        ids.push(id);
      } else {
        const list = await (await request(cloud, '/api/v1/footprint-models?limit=200')).json();
        for (const item of list.contributions || []) {
          if (typeof item.contribution_id === 'string' && /^[a-f0-9]{32}$/.test(item.contribution_id)) {
            ids.push(item.contribution_id);
          }
        }
      }
      const localList = await (await request(local, '/api/v1/footprint-models?limit=200')).json().catch(() => ({ contributions: [] }));
      const localById = new Map((localList.contributions || []).map(c => [c.contribution_id, c]));
      let imported = 0, skipped = 0, upToDate = 0;
      for (const cid of ids) {
        const remote = await (await request(cloud, '/api/v1/footprint-models/' + cid)).json();
        const rec = remote.contribution;
        if (!rec) continue;
        const localHit = localById.get(cid);
        if (!id && localHit && localHit.revision >= (rec.sharing?.revision ?? 0) && localHit.model_id === rec.model?.model_id) {
          upToDate++;
          continue;
        }
        let stepBase64;
        if (rec.model?.model_id && /^[a-f0-9]{64}$/.test(rec.model.model_id)) {
          const buf = await (await request(cloud, '/api/v1/models3d/' + rec.model.model_id)).arrayBuffer();
          stepBase64 = Buffer.from(buf).toString('base64');
        }
        const res = await (await request(local, '/api/v1/footprint-models/import', {
          method: 'POST',
          headers: { 'content-type': 'application/json' },
          body: JSON.stringify({ record: rec, ...(stepBase64 ? { step_base64: stepBase64 } : {}), overwrite_local: false }),
        })).json();
        if (res.status === 'imported') imported++;
        else if (res.status === 'up_to_date') upToDate++;
        else skipped++;
      }
      return { imported, skipped, up_to_date: upToDate, total: ids.length };
    }
    if (action === 'library-components') {
      if (!Number.isSafeInteger(id) || id < 0) throw new Error('Invalid catalog offset');
      return (await request(cloud, '/api/v1/components?limit=1000&offset=' + id)).json();
    }
    if (action === 'library-footprints') {
      if (!Number.isSafeInteger(id) || id < 0) throw new Error('Invalid catalog offset');
      return (await request(cloud, '/api/v1/footprints?limit=50000&offset=' + id)).json();
    }
    if (action === 'library-symbol' || action === 'library-footprint') {
      if (typeof id !== 'string' || !id || id.length > 400 || /[\\/\u0000-\u001f]/.test(id) || id.includes('..')) throw new Error('Invalid library identifier');
      const route = action === 'library-symbol' ? '/api/v1/components/' : '/api/v1/footprints/geometry?ref=';
      return (await request(cloud, route + encodeURIComponent(id))).json();
    }
    if (action === 'status') await refreshDisplayNameIfNeeded();
    let all;
    try { all = JSON.parse(await fs.readFile(index, 'utf8')); }
    catch (e) { if (e.code !== 'ENOENT') throw e; all = {}; }
    const key = JSON.stringify([cloud, session?.account, process.env.AIR_EDA_DATA_DIR || '']);
    const entries = new Map(all[key] || []);
    const pending = all.pending ||= {};
    const originKey = JSON.stringify([cloud,process.env.AIR_EDA_DATA_DIR || '']);
    const sources = new Map(all.sources?.[originKey] || []);
    async function persist() {
      all[key] = [...entries];
      all.sources ||= {};
      all.sources[originKey] = [...sources];
      const tmp = index + '.tmp';
      await fs.writeFile(tmp, JSON.stringify(all), { mode: 0o600 });
      await fs.rename(tmp, index);
    }
    async function reserve(source, hash) {
      const operation = JSON.stringify([key,action,source,hash, ...(teamAction ? [teamId] : [])]);
      const target = pending[operation] ||= randomUUID();
      await persist();
      return {operation,target};
    }
    async function finish(operation, id, entry) {
      if (entry) {
        entries.set(id, entry);
        if (entry.fork) sources.set(id,{remote:entry.remote,author:entry.author});
      }
      if (operation) delete pending[operation];
      await persist();
    }
    const status = () => ({ connected: !!session, accountName: session?.displayName, origin: cloud, links: Object.fromEntries(entries), sources: Object.fromEntries(sources) });
    if (['status', 'login', 'logout'].includes(action)) return status();
    if (action === 'unlink-local') {
      if (typeof id === 'string' && id) {
        entries.delete(id);
        sources.delete(id);
        await persist();
      }
      return status();
    }
    if (!session && action !== 'web' && action !== 'sync-state') throw new Error('ログインしてください。');
    if (action === 'teams') return (await request(cloud, '/api/v1/workspace/project-teams')).json();
    if (action === 'team-projects') return (await request(cloud, '/api/v1/projects?' + teamQuery())).json();
    if (action === 'mine' || action === 'public') {
      return (await request(cloud, '/api/v1/projects?scope=' + action)).json();
    }
    const targetProjectId = action === 'resolve-conflict' ? id?.projectId : id;
    if (typeof targetProjectId !== 'string' || !targetProjectId || targetProjectId.length > 200 || /[\\/\u0000-\u001f]/.test(targetProjectId) || ['.', '..'].includes(targetProjectId)) throw new Error('プロジェクト ID が無効です。');
    const webUrl = remote => cloud + '/?project=' + encodeURIComponent(remote);
    if (action === 'web') { await openBrowser(webUrl(id)); return; }
    if (action === 'preview') {
      const res = await request(cloud, projectPath(id) + '/thumbnail.svg');
      return res.text();
    }
    if (action === 'delete-remote') {
      await request(cloud, projectPath(id), { method: 'DELETE' });
      for (const [localId, entry] of [...entries.entries()]) {
        if (entry.remote === id) entries.delete(localId);
      }
      await persist();
      return status();
    }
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
    const send = async (origin, id, bytes, expected, visibility, description = '', sourceHash, destinationTeam) => {
      const route = expected ? projectPath(id) + '/transfer' :
        '/api/v1/projects/import?' + new URLSearchParams({ project_id: id, visibility, description, transfer_receipt: '1', ...(destinationTeam ? { team_id: destinationTeam } : {}) });
      let result;
      try { result = await (await request(origin, route, { method: expected ? 'PUT' : 'POST', body: bytes,
        headers: { 'content-type': 'application/zip', ...(expected && destinationTeam ? { 'x-air-eda-team-id': destinationTeam } : {}), ...(expected ? { 'if-match': '"' + expected + '"' } : {}) } })).json(); } catch (e) {
        if (e.status !== 409 || expected || !sourceHash) throw e;
        const {versions} = await (await request(origin, projectPath(id) + '/versions')).json();
        const receipt = versions.find(v => v.version === 1 && v.message === 'Desktop transfer ' + sourceHash);
        if (!receipt) throw e;
        return receipt.content_hash;
      }
      if (expected) return result.version.content_hash;
      if (result.current_hash) return result.current_hash;
      // Older services return only the import id. The immutable first
      // checkpoint identifies what was uploaded, even if the Web editor is already editing.
      const versions = await (await request(origin, projectPath(id) + '/versions')).json();
      const first = versions.versions.find(v => v.version === 1);
      if (!first) throw new Error('取り込んだ版を確認できませんでした。');
      return first.content_hash;
    };
    if (action === 'sync-state') {
      const link = entries.get(id);
      if (!link || link.fork) {
        return { state: 'unlinked', linked: false };
      }
      if (!session) {
        return { state: 'offline', linked: true, remote: link.remote, teamId: link.teamId, syncedAt: link.syncedAt };
      }
      let localNow;
      try {
        localNow = await currentHash(local, id);
      } catch {
        return { state: 'unlinked', linked: false };
      }
      let remoteNow;
      try {
        remoteNow = await currentHash(cloud, link.remote);
      } catch (e) {
        if (e && e.status === 404) {
          return { state: 'remote-missing', linked: true, remote: link.remote, teamId: link.teamId, syncedAt: link.syncedAt };
        }
        return { state: 'offline', linked: true, remote: link.remote, teamId: link.teamId, syncedAt: link.syncedAt, error: e?.message };
      }
      const localChanged = localNow !== link.localHash;
      const remoteChanged = remoteNow !== link.remoteHash;
      if (localNow === remoteNow && (localChanged || remoteChanged)) {
        const syncedAt = Date.now();
        await finish(null, id, { ...link, localHash: localNow, remoteHash: remoteNow, syncedAt });
        return { state: 'synced', linked: true, remote: link.remote, teamId: link.teamId, localHash: localNow, remoteHash: remoteNow, syncedAt };
      }
      const state = !localChanged && !remoteChanged
        ? 'synced'
        : localChanged && !remoteChanged
          ? 'local-ahead'
          : !localChanged && remoteChanged
            ? 'remote-ahead'
            : 'conflict';
      return { state, linked: true, remote: link.remote, teamId: link.teamId, localHash: localNow, remoteHash: remoteNow, syncedAt: link.syncedAt };
    }
    if (action === 'open-remote' || action === 'open-team-remote') {
      // Reuse an existing non-fork local cache linked to this cloud project
      // instead of creating duplicate copies every time it is opened.
      let existingLocalId = null;
      let existingLink = null;
      for (const [localId, entry] of entries.entries()) {
        if (!entry.fork && entry.remote === id && (!teamAction || entry.teamId === teamId)) {
          existingLocalId = localId;
          existingLink = entry;
          break;
        }
      }
      if (existingLocalId && existingLink) {
        let localNow = null;
        try {
          localNow = await currentHash(local, existingLocalId);
        } catch (e) {
          if (e && e.status === 404) {
            entries.delete(existingLocalId);
            await persist();
            existingLocalId = null;
            existingLink = null;
          } else {
            throw e;
          }
        }
        if (existingLocalId && existingLink && localNow) {
          const remoteNow = await currentHash(cloud, id);
          const localChanged = localNow !== existingLink.localHash;
          const remoteChanged = remoteNow !== existingLink.remoteHash;
          if (!localChanged && remoteChanged) {
            const remote = await read(cloud, id);
            const nextLocalHash = await send(local, existingLocalId, remote.bytes, existingLink.localHash);
            const syncedAt = Date.now();
            await finish(null, existingLocalId, { ...existingLink, remoteHash: remote.hash, localHash: nextLocalHash, syncedAt });
            return { id: existingLocalId, syncStatus: 'pulled', reused: true };
          }
          if (localChanged && remoteChanged && localNow !== remoteNow) {
            return { id: existingLocalId, syncStatus: 'conflict', reused: true };
          }
          if (localNow === remoteNow && (localChanged || remoteChanged)) {
            await finish(null, existingLocalId, { ...existingLink, localHash: localNow, remoteHash: remoteNow, syncedAt: Date.now() });
          }
          return { id: existingLocalId, syncStatus: localChanged ? 'local-ahead' : 'synced', reused: true };
        }
      }
      const query = teamAction ? teamQuery() : new URLSearchParams({ scope: 'mine' });
      const list = await (await request(cloud, '/api/v1/projects?' + query)).json();
      const source = list.find(project => project.id === id);
      if (!source) throw new Error('このプロジェクトは利用できません。');
      const remote = await read(cloud, id);
      const { operation, target: localId } = await reserve(id, remote.hash);
      const localHash = await send(local, localId, remote.bytes, null, 'private', '', remote.hash);
      await finish(operation, localId, {
        remote: id,
        author: source.owner_name,
        fork: false,
        ...(teamAction ? { teamId } : {}),
        remoteHash: remote.hash,
        localHash,
        syncedAt: Date.now(),
      });
      return { id: localId, syncStatus: 'checked-out', reused: false };
    }
    if (action === 'copy' || action === 'checkout' || action === 'team-checkout') {
      const query = teamAction ? teamQuery() : new URLSearchParams({ scope: action === 'copy' ? 'public' : 'mine' });
      const list = await (await request(cloud, '/api/v1/projects?' + query)).json();
      const source = list.find(project => project.id === id);
      if (!source) throw new Error('このプロジェクトは利用できません。');
      const remote = await read(cloud, id);
      const {operation,target:localId} = await reserve(id,remote.hash);
      const localHash = await send(local, localId, remote.bytes, null, 'private', '', remote.hash);
      await finish(operation, localId, { remote: id, author: source.owner_name, fork: source.visibility === 'public',
        ...(teamAction ? { teamId } : {}),
        remoteHash: remote.hash, localHash, syncedAt: Date.now() });
      return { id: localId };
    }
    if (action === 'resolve-conflict') {
      const payload = typeof id === 'object' && id ? id : null;
      const projectId = payload?.projectId;
      const resolution = payload?.resolution;
      if (typeof projectId !== 'string' || !projectId) throw new Error('プロジェクト ID が無効です。');
      const conflictLink = entries.get(projectId);
      if (!conflictLink || conflictLink.fork) throw new Error('クラウド保存先がありません。');
      if (resolution === 'keep-local') {
        const snapshot = await read(local, projectId);
        const remoteNow = await currentHash(cloud, conflictLink.remote);
        const source = sources.get(projectId);
        const description = source ? '元の設計 · ' + source.author + ' · ' + webUrl(source.remote) : '';
        const remoteHash = await send(cloud, conflictLink.remote, snapshot.bytes, remoteNow, 'private', description, snapshot.hash, conflictLink.teamId);
        const syncedAt = Date.now();
        await finish(null, projectId, { ...conflictLink, localHash: snapshot.hash, remoteHash, syncedAt });
        return { state: 'synced', action: 'pushed', syncedAt };
      }
      if (resolution === 'keep-remote' || resolution === 'save-copy') {
        let copyId;
        if (resolution === 'save-copy') {
          const localSnapshot = await read(local, projectId);
          copyId = randomUUID();
          await send(local, copyId, localSnapshot.bytes, null, 'private', '', localSnapshot.hash);
        }
        const remote = await read(cloud, conflictLink.remote);
        const localNow = await currentHash(local, projectId);
        const nextLocalHash = await send(local, projectId, remote.bytes, localNow);
        const syncedAt = Date.now();
        await finish(null, projectId, { ...conflictLink, remoteHash: remote.hash, localHash: nextLocalHash, syncedAt });
        return { state: 'synced', action: 'pulled', syncedAt, ...(copyId ? { copyId } : {}) };
      }
      throw new Error('無効な競合解決方法です。');
    }
    const link = entries.get(id);
    if (action === 'sync') {
      if (!link || link.fork) throw new Error('クラウド保存先がありません。');
      const [localNow, remoteNow] = await Promise.all([
        currentHash(local, id),
        currentHash(cloud, link.remote),
      ]);
      const localChanged = localNow !== link.localHash;
      const remoteChanged = remoteNow !== link.remoteHash;
      if (localNow === remoteNow || (!localChanged && !remoteChanged)) {
        const syncedAt = Date.now();
        if (localChanged || remoteChanged) {
          await finish(null, id, { ...link, localHash: localNow, remoteHash: remoteNow, syncedAt });
        }
        return { action: 'noop', state: 'synced', syncedAt: link.syncedAt || syncedAt };
      }
      if (localChanged && !remoteChanged) {
        const snapshot = await read(local, id);
        const source = sources.get(id);
        const description = source ? '元の設計 · ' + source.author + ' · ' + webUrl(source.remote) : '';
        const remoteHash = await send(cloud, link.remote, snapshot.bytes, link.remoteHash, 'private', description, snapshot.hash, link.teamId);
        const syncedAt = Date.now();
        await finish(null, id, { ...link, localHash: snapshot.hash, remoteHash, syncedAt });
        return { action: 'pushed', state: 'synced', syncedAt, url: webUrl(link.remote) };
      }
      if (!localChanged && remoteChanged) {
        const remote = await read(cloud, link.remote);
        const nextLocalHash = await send(local, id, remote.bytes, link.localHash);
        const syncedAt = Date.now();
        await finish(null, id, { ...link, remoteHash: remote.hash, localHash: nextLocalHash, syncedAt });
        return { action: 'pulled', state: 'synced', syncedAt };
      }
      return { action: 'conflict', state: 'conflict', remote: link.remote, localHash: localNow, remoteHash: remoteNow };
    }
    if (action === 'pull') {
      if (!link) throw new Error('クラウド保存先がありません。');
      const remote = await read(cloud, link.remote);
      const localHash = await send(local, id, remote.bytes, link.localHash);
      await finish(null, id, { ...link, remoteHash: remote.hash, localHash, syncedAt: Date.now() });
      return status();
    }
    if (action === 'push' || action === 'publish' || action === 'push-team') {
      if (teamAction && link && !link.fork) throw new Error('このプロジェクトにはすでに保存先があります。');
      const publishing = action === 'publish';
      const existing = !publishing && link && !link.fork ? link : null;
      const snapshot = await read(local, id);
      const {operation,target:remoteId} = existing ? {target:existing.remote} : await reserve(id,snapshot.hash);
      const source = sources.get(id);
      const description = source ? '元の設計 · ' + source.author + ' · ' + webUrl(source.remote) : '';
      const destinationTeam = teamAction ? teamId : existing?.teamId;
      const remoteHash = await send(cloud, remoteId, snapshot.bytes, existing?.remoteHash, publishing ? 'public' : 'private', description, snapshot.hash, destinationTeam);
      await finish(operation, id, publishing ? null : { remote: remoteId, fork: false, localHash: snapshot.hash, remoteHash,
        source, teamId: destinationTeam, syncedAt: Date.now() });
      return { url: webUrl(remoteId) };
    }
    throw new Error('Unknown desktop action');
  }
  return async (action, id, teamId) => {
    if (['status', 'sync-state', 'mine', 'public', 'teams', 'team-projects', 'preview','library-models','library-model-file','library-components','library-footprints','library-symbol','library-footprint','model-sync-from-cloud'].includes(action)) return invoke(action, id, teamId);
    if (busy) throw new Error('実行中の操作が終わってから再度お試しください。');
    busy = true;
    try { return await invoke(action, id, teamId); } finally { busy = false; }
  };
}
module.exports = { createCloudWorkspace };
