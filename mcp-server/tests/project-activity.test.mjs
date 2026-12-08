import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { fileURLToPath } from 'node:url';
import { Client } from '@modelcontextprotocol/client';
import { StdioClientTransport } from '@modelcontextprotocol/client/stdio';

test('named live work scopes headers, reports progress, honors Stop and restores with exact guards', async () => {
  const calls = []; let stopped = false;
  const backend = createServer(async (req, res) => {
    const chunks = []; for await (const c of req) chunks.push(c);
    const raw = Buffer.concat(chunks).toString();
    const body = raw ? JSON.parse(raw) : null;
    calls.push({ path: req.url, method: req.method, headers: req.headers, body });
    res.setHeader('content-type', 'application/json');
    if (req.url.endsWith('/activity') && req.method === 'POST') return res.end(JSON.stringify({ activity_id: body.id, status: 'running' }));
    if (req.url.includes('/activity/work-') && body.status === 'running' && stopped) { res.statusCode = 409; return res.end(JSON.stringify({ error: 'activity is stopped; no edit applied' })); }
    if (req.url.endsWith('/validation')) return res.end(JSON.stringify({ report: { issues: [] } }));
    if (req.url.endsWith('/changesets')) return res.end(JSON.stringify({ project: { schematic: { components: [] } }, applied_changeset_id: 'cs-1' }));
    return res.end('{}');
  });
  backend.listen(0, '127.0.0.1'); await once(backend, 'listening');
  const client = new Client({ name: 'live-work-test', version: '1' });
  const transport = new StdioClientTransport({ command: process.execPath, args: [fileURLToPath(new URL('../dist/index.js', import.meta.url))], env: { ...process.env, AIR_EDA_API_BASE: `http://127.0.0.1:${backend.address().port}` }, stderr: 'pipe' });
  const call = (name, args) => client.callTool({ name, arguments: args });
  try {
    await client.connect(transport);
    const response = await call('begin_project_activity', { project_id: 'board one', title: '電源回路を作成' });
    const id = JSON.parse(response.content[0].text).activity_id;
    assert.match(id, /^work-/);
    await call('update_project_activity', { project_id: 'board one', detail: '部品を確認中' });
    assert.deepEqual(calls.at(-1).body, { status: 'running', detail: '部品を確認中' });
    const edit = await call('apply_changeset', { project_id: 'board one', operations: [{ op: 'update_constraint', rule: 'test' }], rationale: '電源を接続' });
    assert.notEqual(edit.isError, true, JSON.stringify(edit));
    const write = calls.find((c) => c.path.endsWith('/changesets'));
    assert.equal(write.headers['x-air-eda-activity'], id);
    assert.equal(write.headers['x-air-eda-source'], 'ai');
    assert.equal(Buffer.from(write.headers['x-air-eda-title'], 'hex').toString(), '電源を接続');
    await call('get_project', { project_id: 'unrelated' });
    assert.equal(calls.at(-1).headers['x-air-eda-activity'], undefined);
    const count = calls.filter((c) => c.path.endsWith('/changesets')).length;
    stopped = true;
    const blocked = await call('apply_changeset', { project_id: 'board one', operations: [{ op: 'update_constraint', rule: 'blocked' }] });
    assert.equal(blocked.isError, true);
    assert.equal(calls.filter((c) => c.path.endsWith('/changesets')).length, count);
    await call('preview_project_activity_restore', { project_id: 'board one', activity_id: id, position: 'before' });
    assert.equal(calls.at(-1).headers['x-air-eda-activity'], undefined);
    await call('restore_project_activity', { project_id: 'board one', activity_id: id, position: 'before', expected_hash: 'reviewed', expected_sequence: 2 });
    assert.deepEqual(calls.at(-1).body, { activity_id: id, position: 'before', expected_hash: 'reviewed', expected_sequence: 2 });
    await call('get_project', { project_id: 'board one' });
    assert.equal(calls.at(-1).headers['x-air-eda-activity'], undefined);
  } finally { await client.close(); backend.closeAllConnections(); await new Promise(resolve => backend.close(resolve)); }
});
