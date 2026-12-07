import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { Client } from '@modelcontextprotocol/client';
import { StdioClientTransport } from '@modelcontextprotocol/client/stdio';

test('project version tools preserve hashes, download binary ZIPs and import under a new ID', async () => {
  const calls = [];
  const server = createServer(async (req, res) => {
    const chunks = []; for await (const chunk of req) chunks.push(chunk);
    const raw = Buffer.concat(chunks);
    calls.push({ url: req.url, method: req.method, raw, body: req.headers['content-type'] === 'application/zip' ? null : raw.length ? JSON.parse(raw) : null });
    if (req.url.includes('/download?')) { res.setHeader('content-type', 'application/zip'); res.end(Buffer.from([80, 75, 3, 4, 0, 255])); return; }
    res.setHeader('content-type', 'application/json');
    res.end(JSON.stringify({ current_hash: 'a'.repeat(64), id: 'copy', files: [] }));
  });
  server.listen(0, '127.0.0.1'); await once(server, 'listening');
  const output = await mkdtemp(join(tmpdir(), 'air-eda-version-mcp-'));
  const client = new Client({ name: 'project-version-test', version: '1' });
  const transport = new StdioClientTransport({ command: process.execPath, args: [fileURLToPath(new URL('../dist/index.js', import.meta.url))], env: { ...process.env, AIR_EDA_API_BASE: `http://127.0.0.1:${server.address().port}` }, stderr: 'pipe' });
  const call = async (name, args) => client.callTool({ name, arguments: args });
  try {
    await client.connect(transport);
    const listed = await call('list_project_versions', { project_id: 'my-board' });
    const hash = JSON.parse(listed.content[0].text).current_hash;
    await call('save_project_version', { project_id: 'my-board', message: 'reviewed', expected_hash: hash });
    assert.deepEqual(calls.at(-1).body, { message: 'reviewed', expected_hash: hash });
    await call('compare_project_version', { project_id: 'my-board', version: 1, to_version: 2 });
    assert.match(calls.at(-1).url, /versions\/1\/diff\?to=2$/);
    await call('restore_project_version', { project_id: 'my-board', version: 1, expected_hash: hash });
    assert.deepEqual(calls.at(-1).body, { expected_hash: hash });
    await call('list_project_working_copies', { project_id: 'my-board' });
    assert.equal(calls.at(-1).url, '/api/v1/projects/my-board/working-copies');
    await call('create_project_working_copy', { project_id: 'my-board', version: 1, working_copy_id: 'agent-copy' });
    assert.equal(calls.at(-1).url, '/api/v1/projects/my-board/versions/1/working-copies');
    assert.deepEqual(calls.at(-1).body, { project_id: 'agent-copy' });
    await call('review_project_working_copy', { working_copy_id: 'agent-copy' });
    assert.equal(calls.at(-1).url, '/api/v1/projects/agent-copy/working-copy/review');
    await call('apply_project_working_copy', { working_copy_id: 'agent-copy', review_token: 'review-token', acknowledge_issues: true });
    assert.equal(calls.at(-1).url, '/api/v1/projects/agent-copy/working-copy/apply');
    assert.deepEqual(calls.at(-1).body, { review_token: 'review-token', acknowledge_issues: true });
    await call('get_library_part' , { project_id: 'my-board', component_id: 'test_r' });
    assert.equal(calls.at(-1).url, '/api/v1/projects/my-board/library/components/test_r');
    await call('get_footprint_geometry', { project_id: 'my-board', footprint_ref: 'Test:R' });
    assert.equal(calls.at(-1).url, '/api/v1/projects/my-board/library/footprint?ref=Test%3AR');
    const exported = await call('download_project_archive', { project_id: 'my-board', output_dir: output, version: 1, include_history: true });
    const result = JSON.parse(exported.content[0].text);
    assert.equal(result.bytes, 6); assert.match(calls.at(-1).url, /include_history=true&version=1/);
    assert.deepEqual(await readFile(result.path), Buffer.from([80, 75, 3, 4, 0, 255]));
    const duplicate = await call('download_project_archive', { project_id: 'my-board', output_dir: output, version: 1 });
    assert.equal(duplicate.isError, true); assert.match(duplicate.content[0].text, /EEXIST/);
    await call('import_project_archive', { archive_path: result.path, project_id: 'copy' });
    assert.equal(calls.at(-1).url, '/api/v1/projects/import?project_id=copy');
    assert.deepEqual(calls.at(-1).raw, Buffer.from([80, 75, 3, 4, 0, 255]));
  } finally { await client.close(); server.closeAllConnections(); await new Promise(resolve => server.close(resolve)); await rm(output, { recursive: true, force: true }); }
});
