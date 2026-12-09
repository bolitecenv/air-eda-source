const test = require('node:test');
const assert = require('node:assert/strict');
const http = require('node:http');
const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const { renderCallbackPage, resolveDisplayName } = require('./cloud-auth.cjs');
const { createCloudWorkspace } = require('./cloud.cjs');

test('renderCallbackPage produces branded self-contained HTML for success, cancel, and invalid states', () => {
  const success = renderCallbackPage('success');
  assert.match(success, /^<!doctype html>/i);
  assert.match(success, /AIR-eda へのログインが完了しました/);
  assert.match(success, /prefers-color-scheme: dark/);
  assert.doesNotMatch(success, /<script/i);

  const cancel = renderCallbackPage('cancel');
  assert.match(cancel, /ログインをキャンセルしました/);
  assert.doesNotMatch(cancel, /<script/i);

  const invalid = renderCallbackPage('invalid');
  assert.match(invalid, /この認証リクエストは無効です/);
  assert.doesNotMatch(invalid, /<script/i);
});

test('resolveDisplayName prefers trimmed display_name and falls back to user_id', () => {
  assert.equal(resolveDisplayName({ user_id: 'u_123', display_name: '  octocat  ' }), 'octocat');
  assert.equal(resolveDisplayName({ user_id: 'u_123', display_name: '   ' }), 'u_123');
  assert.equal(resolveDisplayName({ user_id: 'u_123' }), 'u_123');
  assert.equal(resolveDisplayName({}, 'fallback-id'), 'fallback-id');
});

test('status refreshes legacy cached user_id displayName from /api/v1/mcp/identity', async (t) => {
  if (process.platform !== 'darwin') {
    t.skip('plainSessionFile cache refresh test uses macOS plainSessionFile path');
    return;
  }
  let identityCalls = 0;
  const server = http.createServer((req, res) => {
    if (req.url === '/api/v1/mcp/identity' && req.headers.authorization === 'Bearer test-token') {
      identityCalls += 1;
      res.writeHead(200, { 'content-type': 'application/json' });
      res.end(JSON.stringify({ user_id: 'u_abcdef0123456789', display_name: 'octocat' }));
      return;
    }
    res.writeHead(404).end();
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  t.after(() => server.close());

  const origin = `http://127.0.0.1:${server.address().port}`;
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'air-eda-cloud-test-'));
  t.after(() => fs.rm(dir, { recursive: true, force: true }));

  await fs.writeFile(
    path.join(dir, 'cloud-session.json'),
    JSON.stringify({
      cloud: origin,
      token: 'test-token',
      account: 'u_abcdef0123456789',
      displayName: 'u_abcdef0123456789',
      client: 'client-1',
    }),
  );

  const cloud = createCloudWorkspace({
    local: 'http://127.0.0.1:1',
    cloud: origin,
    directory: dir,
    openBrowser: async () => {},
  });

  const first = await cloud('status');
  assert.equal(first.connected, true);
  assert.equal(first.accountName, 'octocat');
  assert.equal(identityCalls, 1);

  const second = await cloud('status');
  assert.equal(second.accountName, 'octocat');
  assert.equal(identityCalls, 1);

  const saved = JSON.parse(await fs.readFile(path.join(dir, 'cloud-session.json'), 'utf8'));
  assert.equal(saved.displayName, 'octocat');
});
