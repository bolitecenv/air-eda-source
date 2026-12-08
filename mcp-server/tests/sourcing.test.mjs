import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { fileURLToPath } from 'node:url';
import { Client } from '@modelcontextprotocol/client';
import { StdioClientTransport } from '@modelcontextprotocol/client/stdio';

test('sourcing tools preserve revision precision, grouped identities and preview default', async () => {
  const calls = [];
  const server = createServer(async (req, res) => {
    let raw = ''; for await (const chunk of req) raw += chunk;
    calls.push({ url: req.url, method: req.method, body: raw ? JSON.parse(raw) : null });
    res.setHeader('content-type', 'application/json');
    if (req.url.includes('/sourcing/catalog')) res.end(JSON.stringify({ items: [{ id: 'C11702', stock: null }], mode: 'reviewed_snapshot' }));
    else if (req.url.includes('/export/jlcpcb-bom')) { res.statusCode = 422; res.end(JSON.stringify({ error: 'supplier mapping incomplete' })); }
    else if (req.method === 'POST') res.end(JSON.stringify({ applied: calls.at(-1).body.apply, safe_to_apply: true }));
    else res.end(JSON.stringify({ revision: '18446744073709551614', groups: [] }));
  });
  server.listen(0, '127.0.0.1'); await once(server, 'listening');
  const client = new Client({ name: 'sourcing-test', version: '1' });
  const transport = new StdioClientTransport({ command: process.execPath, args: [fileURLToPath(new URL('../dist/index.js', import.meta.url))], env: { ...process.env, AIR_EDA_API_BASE: `http://127.0.0.1:${server.address().port}` }, stderr: 'pipe' });
  try {
    await client.connect(transport);
    const read = await client.callTool({ name: 'get_project_sourcing', arguments: { project_id: 'test' } });
    assert.equal(JSON.parse(read.content[0].text).revision, '18446744073709551614');
    assert.ok(read.content[0].text.length < 100);
    await client.callTool({ name: 'search_sourcing_candidates', arguments: { q: '1k 0402', footprint_ref: 'Resistor_SMD:R_0402_1005Metric' } });
    assert.equal(new URL(calls.at(-1).url, 'http://local').searchParams.get('q'), '1k 0402');
    const args = { project_id: 'test', expected_revision: '18446744073709551614', catalog_revision: 'snapshot', board_quantity: 5,
      selections: [{ component_paths: ['/top/i/a/c/r1', '/top/i/b/c/r1'], expected_value: '1k', expected_footprint: 'Resistor_SMD:R_0402_1005Metric', method: 'jlcpcb', candidate_id: 'C11702' }] };
    const preview = await client.callTool({ name: 'set_project_sourcing', arguments: args });
    assert.equal(JSON.parse(preview.content[0].text).applied, false);
    assert.equal(calls.at(-1).body.expected_revision, args.expected_revision);
    assert.deepEqual(calls.at(-1).body.selections, args.selections);
    const applied = await client.callTool({ name: 'set_project_sourcing', arguments: { ...args, apply: true } });
    assert.equal(JSON.parse(applied.content[0].text).applied, true);
    const blocked = await client.callTool({ name: 'export_jlcpcb_bom', arguments: { project_id: 'test' } });
    assert.equal(blocked.isError, true); assert.match(blocked.content[0].text, /mapping incomplete/);
    assert.match(calls.at(-1).url, /draft=false$/);
  } finally { await client.close(); server.closeAllConnections(); await new Promise(resolve => server.close(resolve)); }
});
