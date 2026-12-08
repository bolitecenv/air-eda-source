import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { fileURLToPath } from 'node:url';
import { Client } from '@modelcontextprotocol/client';
import { StdioClientTransport } from '@modelcontextprotocol/client/stdio';

test('functional blocks and per-page checks reach both schematic endpoints', async () => {
  const calls = [];
  const blocks = [{ name: 'MCU core', component_ids: ['u1', 'c1', 'r1'] }];
  const server = createServer(async (req, res) => {
    let raw = '';
    for await (const chunk of req) raw += chunk;
    calls.push({ path: req.url, body: raw ? JSON.parse(raw) : null });
    res.setHeader('content-type', 'application/json');
    if (req.url.endsWith('/arrange')) {
      res.end(JSON.stringify({ placed: 3, kept: 0, zones: [], blocks, project: { large: true } }));
    } else if (req.url.endsWith('/design-check')) {
      res.end(JSON.stringify({ report: { issues: [{ code: 'SCH_SHEET_COMPLEXITY', severity: 'warning', message: 'Review this page', location: {} }] } }));
    } else { res.statusCode = 404; res.end('{}'); }
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const client = new Client({ name: 'schematic-organization-test', version: '1' });
  const transport = new StdioClientTransport({
    command: process.execPath,
    args: [fileURLToPath(new URL('../dist/index.js', import.meta.url))],
    env: { ...process.env, AIR_EDA_API_BASE: `http://127.0.0.1:${server.address().port}` },
    stderr: 'pipe',
  });
  try {
    await client.connect(transport);
    for (const [name, extra, path] of [
      ['arrange_schematic', {}, '/schematic'],
      ['arrange_module_schematic', { module_id: 'mcu core' }, '/modules/mcu%20core'],
    ]) {
      const response = await client.callTool({ name, arguments: { project_id: 'p', ...extra, blocks, replace: true } });
      assert.ok(!response.isError, JSON.stringify(response));
      assert.deepEqual(calls.at(-2), { path: `/api/v1/projects/p${path}/arrange`, body: { blocks, replace: true } });
      assert.equal(calls.at(-1).path, `/api/v1/projects/p${path}/design-check`);
      const result = JSON.parse(response.content[0].text);
      assert.deepEqual(result.blocks, blocks);
      assert.equal(result.project, undefined);
      assert.equal(result.validation.issues[0].code, 'SCH_SHEET_COMPLEXITY');
    }
    for (const [extra, path] of [[{}, '/schematic'], [{ module_id: 'mcu core' }, '/modules/mcu%20core']]) {
      const response = await client.callTool({ name: 'run_design_check', arguments: { project_id: 'p', ...extra } });
      assert.ok(!response.isError);
      assert.equal(calls.at(-1).path, `/api/v1/projects/p${path}/design-check`);
    }
    const count = calls.length;
    const invalid = await client.callTool({ name: 'arrange_schematic', arguments: { project_id: 'p', blocks: [{ name: 'Empty', component_ids: [] }] } });
    assert.equal(invalid.isError, true);
    assert.equal(calls.length, count);
  } finally {
    await client.close();
    server.closeAllConnections();
    await new Promise(resolve => server.close(resolve));
  }
});
