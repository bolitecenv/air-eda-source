import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { fileURLToPath } from 'node:url';
import { Client } from '@modelcontextprotocol/client';
import { StdioClientTransport } from '@modelcontextprotocol/client/stdio';

test('DC tools preserve saved inputs/revision and make mesh geometry opt-in', async () => {
  const calls = [];
  const server = createServer(async (req, res) => {
    const chunks = []; for await (const chunk of req) chunks.push(chunk);
    const raw = Buffer.concat(chunks).toString();
    calls.push({ method: req.method, url: req.url, body: raw ? JSON.parse(raw) : null });
    res.setHeader('content-type', 'application/json');
    if (req.url.includes('missing/analyze')) { res.statusCode = 404; res.end(JSON.stringify({ error: 'DC case not found' })); return; }
    res.end(JSON.stringify(req.method === 'POST' ? { fingerprint: 'snapshot', case: { id: 'case 1' }, status: 'unverified', result: { cells: [{ contours: [] }], warnings: ['refine mesh'] } } : { revision: '9007199254740999', cases: [] }));
  });
  server.listen(0, '127.0.0.1'); await once(server, 'listening');
  const client = new Client({ name: 'dc-contract-test', version: '1' });
  const transport = new StdioClientTransport({ command: process.execPath, args: [fileURLToPath(new URL('../dist/index.js', import.meta.url))], env: { ...process.env, AIR_EDA_API_BASE: `http://127.0.0.1:${server.address().port}` }, stderr: 'pipe' });
  const call = async (name, args) => client.callTool({ name, arguments: args });
  try {
    await client.connect(transport);
    const conditions = await call('get_dc_analysis_conditions', { project_id: 'board' });
    assert.equal(JSON.parse(conditions.content[0].text).revision, '9007199254740999');
    assert.equal(calls.at(-1).url, '/api/v1/projects/board/board/dc-analysis');
    const dcCase = { id: 'case 1', name: 'DC', net: 'VCC', source: { pad_key: 'physical-source', voltage_v: 5 }, loads: [{ id: 'sink', pad_key: 'physical-load', current_a: 2, min_voltage_v: null }], layers: [{ layer: 'front_copper', copper_um: null, z_mm: null }], temperature_c: null, via_plating_um: null, mesh_step_mm: null };
    await call('set_dc_analysis_conditions', { project_id: 'board', expected_revision: '9007199254740999', cases: [dcCase] });
    assert.deepEqual(calls.at(-1), { method: 'PUT', url: '/api/v1/projects/board/board/dc-analysis', body: { expected_revision: '9007199254740999', cases: [dcCase] } });
    const summary = JSON.parse((await call('analyze_dc_distribution', { project_id: 'board', case_id: 'case 1' })).content[0].text);
    assert.equal(calls.at(-1).url, '/api/v1/projects/board/board/dc-analysis/case%201/analyze');
    assert.equal(summary.status, 'unverified'); assert.deepEqual(summary.case, { id: 'case 1' });
    assert.equal(summary.result.cells, undefined); assert.equal(summary.result.cell_count, 1);
    const field = JSON.parse((await call('analyze_dc_distribution', { project_id: 'board', case_id: 'case 1', include_field: true })).content[0].text);
    assert.equal(field.result.cells.length, 1);
    const missing = await call('analyze_dc_distribution', { project_id: 'board', case_id: 'missing' });
    assert.equal(missing.isError, true); assert.match(missing.content[0].text, /DC case not found/);
  } finally { await client.close(); server.closeAllConnections(); await new Promise((resolve) => server.close(resolve)); }
});
