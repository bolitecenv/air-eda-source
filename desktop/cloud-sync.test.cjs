const test = require('node:test');
const assert = require('node:assert/strict');
const http = require('node:http');
const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const { createCloudWorkspace } = require('./cloud.cjs');

function createMockProjectServer(initialProjects = {}) {
  const projects = new Map(Object.entries(initialProjects));
  const server = http.createServer(async (req, res) => {
    const url = new URL(req.url, 'http://127.0.0.1');
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    const body = Buffer.concat(chunks);

    if (req.method === 'GET' && url.pathname === '/api/v1/projects') {
      const list = [...projects.entries()].map(([id, p]) => ({
        id,
        name: p.name || id,
        owner_name: p.owner_name || 'Alice',
        visibility: p.visibility || 'private',
      }));
      res.writeHead(200, { 'content-type': 'application/json' });
      res.end(JSON.stringify(list));
      return;
    }
    if (req.method === 'POST' && url.pathname === '/api/v1/projects/import') {
      const id = url.searchParams.get('project_id');
      const hash = 'h-' + body.toString('utf8');
      projects.set(id, { bytes: body, hash, visibility: url.searchParams.get('visibility') || 'private' });
      res.writeHead(200, { 'content-type': 'application/json' });
      res.end(JSON.stringify({ id, current_hash: hash }));
      return;
    }
    const match = url.pathname.match(/^\/api\/v1\/projects\/([^/]+)\/(versions|download|transfer)$/);
    if (match) {
      const id = decodeURIComponent(match[1]);
      const kind = match[2];
      const rec = projects.get(id);
      if (!rec) {
        res.writeHead(404, { 'content-type': 'application/json' });
        res.end(JSON.stringify({ error: 'not found' }));
        return;
      }
      if (req.method === 'GET' && kind === 'versions') {
        res.writeHead(200, { 'content-type': 'application/json' });
        res.end(JSON.stringify({ current_hash: rec.hash, versions: [{ version: 1, content_hash: rec.hash }] }));
        return;
      }
      if (req.method === 'GET' && kind === 'download') {
        res.writeHead(200, { 'content-type': 'application/zip', etag: `"${rec.hash}"`, 'content-length': String(rec.bytes.length) });
        res.end(rec.bytes);
        return;
      }
      if (req.method === 'PUT' && kind === 'transfer') {
        const expected = req.headers['if-match']?.replace(/^"|"$/g, '');
        if (expected && expected !== rec.hash) {
          res.writeHead(409, { 'content-type': 'application/json' });
          res.end(JSON.stringify({ error: 'conflict' }));
          return;
        }
        const hash = 'h-' + body.toString('utf8');
        rec.bytes = body;
        rec.hash = hash;
        res.writeHead(200, { 'content-type': 'application/json' });
        res.end(JSON.stringify({ version: { content_hash: hash } }));
        return;
      }
    }
    res.writeHead(404);
    res.end();
  });
  return new Promise((resolve) => {
    server.listen(0, '127.0.0.1', () => {
      const { port } = server.address();
      resolve({
        origin: `http://127.0.0.1:${port}`,
        projects,
        close: () => new Promise((r) => server.close(r)),
      });
    });
  });
}

test('open-remote reuses link, auto-pulls updates, pushes local edits, and resolves conflicts cleanly', async (t) => {
  if (process.platform !== 'darwin') {
    t.skip('uses macOS plainSessionFile path without Electron safeStorage');
    return;
  }
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'air-cloud-sync-'));
  const localSrv = await createMockProjectServer();
  const cloudSrv = await createMockProjectServer({
    'remote-1': { bytes: Buffer.from('v1'), hash: 'h-v1', owner_name: 'Tama', visibility: 'private' },
  });
  try {
    // Seed macOS plain session (or skip safeStorage on darwin)
    await fs.writeFile(
      path.join(dir, 'cloud-session.json'),
      JSON.stringify({ cloud: cloudSrv.origin, token: 'tok', account: 'tama', displayName: 'Tama', client: 'desktop' }),
      { mode: 0o600 },
    );
    const ws = createCloudWorkspace({ local: localSrv.origin, cloud: cloudSrv.origin, directory: dir, openBrowser: async () => {} });

    // 1. First open-remote checks out into a new local project
    const opened1 = await ws('open-remote', 'remote-1');
    assert.equal(opened1.reused, false);
    assert.equal(opened1.syncStatus, 'checked-out');
    const localId = opened1.id;
    assert.equal(localSrv.projects.get(localId).bytes.toString('utf8'), 'v1');

    // 2. Second open-remote reuses the SAME localId (no duplicate copy!)
    const opened2 = await ws('open-remote', 'remote-1');
    assert.equal(opened2.reused, true);
    assert.equal(opened2.id, localId);
    assert.equal(opened2.syncStatus, 'synced');
    assert.equal(localSrv.projects.size, 1);

    // 3. Cloud updates to v2 -> sync-state detects remote-ahead -> open-remote auto-pulls
    cloudSrv.projects.get('remote-1').bytes = Buffer.from('v2');
    cloudSrv.projects.get('remote-1').hash = 'h-v2';
    const stRemote = await ws('sync-state', localId);
    assert.equal(stRemote.state, 'remote-ahead');
    const opened3 = await ws('open-remote', 'remote-1');
    assert.equal(opened3.id, localId);
    assert.equal(opened3.syncStatus, 'pulled');
    assert.equal(localSrv.projects.get(localId).bytes.toString('utf8'), 'v2');

    // 4. Local edits to v3 -> sync-state detects local-ahead -> sync auto-pushes
    localSrv.projects.get(localId).bytes = Buffer.from('v3');
    localSrv.projects.get(localId).hash = 'h-v3';
    const stLocal = await ws('sync-state', localId);
    assert.equal(stLocal.state, 'local-ahead');
    const pushed = await ws('sync', localId);
    assert.equal(pushed.action, 'pushed');
    assert.equal(pushed.state, 'synced');
    assert.equal(cloudSrv.projects.get('remote-1').bytes.toString('utf8'), 'v3');

    // 5. Diverged edits (both local and cloud changed) -> conflict -> save-copy preserves local and pulls remote
    localSrv.projects.get(localId).bytes = Buffer.from('v4-local');
    localSrv.projects.get(localId).hash = 'h-v4-local';
    cloudSrv.projects.get('remote-1').bytes = Buffer.from('v4-cloud');
    cloudSrv.projects.get('remote-1').hash = 'h-v4-cloud';
    const stConflict = await ws('sync', localId);
    assert.equal(stConflict.action, 'conflict');
    assert.equal(stConflict.state, 'conflict');

    const resolved = await ws('resolve-conflict', { projectId: localId, resolution: 'save-copy' });
    assert.equal(resolved.state, 'synced');
    assert.ok(resolved.copyId);
    assert.equal(localSrv.projects.get(localId).bytes.toString('utf8'), 'v4-cloud');
    assert.equal(localSrv.projects.get(resolved.copyId).bytes.toString('utf8'), 'v4-local');

    // 6. Another conflict -> keep-local overwrites cloud cleanly
    localSrv.projects.get(localId).bytes = Buffer.from('v5-local');
    localSrv.projects.get(localId).hash = 'h-v5-local';
    cloudSrv.projects.get('remote-1').bytes = Buffer.from('v5-cloud');
    cloudSrv.projects.get('remote-1').hash = 'h-v5-cloud';
    const kept = await ws('resolve-conflict', { projectId: localId, resolution: 'keep-local' });
    assert.equal(kept.state, 'synced');
    assert.equal(kept.action, 'pushed');
    assert.equal(cloudSrv.projects.get('remote-1').bytes.toString('utf8'), 'v5-local');
  } finally {
    await localSrv.close();
    await cloudSrv.close();
    await fs.rm(dir, { recursive: true, force: true });
  }
});
