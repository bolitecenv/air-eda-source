import assert from 'node:assert/strict';
import {test} from 'node:test';
import {createServer} from 'node:http';
import {once} from 'node:events';
import {fileURLToPath} from 'node:url';
import {Client} from '@modelcontextprotocol/client';
import {StdioClientTransport} from '@modelcontextprotocol/client/stdio';

test('DFM comparison stays read-only and bounds default tool output without hiding unknown coverage', async () => {
  const calls = [];
  const response = { approximate: true, affects_fabrication_gate: false, categories: [
    { id: 'slot_width', coverage: 'partial', total: {danger: 4, warning: 0, good: 0}, layers: [{ layer: 'plated_drill', measured_count: 4, samples: [{value_mm: 0.6}] }] },
    { id: 'bga_pad', coverage: 'unavailable', total: null, displayed: null, layers: [] },
  ], reference_checks: [{id: 'mask_region_clearance', classification: 'reference_geometry_only', affects_fabrication_gate: false, automatic_reroute_required: false, total_candidates: 243, layers: [{layer: 'front_mask', measured_count: 243, samples: [{value_mm: 0.05}]}]}] };
  const server = createServer((req, res) => {
    calls.push({method: req.method, path: req.url});
    res.setHeader('content-type', 'application/json');
    res.end(JSON.stringify(response));
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const client = new Client({name: 'comparison-test', version: '1'});
  const unpack = (r) => JSON.parse(r.content.find(c => c.type === 'text').text);
  try {
    await client.connect(new StdioClientTransport({command: process.execPath, args: [fileURLToPath(new URL('../dist/index.js', import.meta.url))], env: {...process.env, AIR_EDA_API_BASE: `http://127.0.0.1:${server.address().port}`}, stderr: 'pipe'}));
    assert.equal((await client.listTools()).tools.find(t => t.name === 'compare_jlcdfm').annotations.readOnlyHint, true);
    const project_id = 'profile/one';
    const summary = unpack(await client.callTool({name: 'compare_jlcdfm', arguments: {project_id}}));
    assert.equal(summary.categories[0].layers[0].samples, undefined);
    assert.equal(summary.categories[0].layers[0].samples_omitted, true);
    assert.equal(summary.categories[0].layers[0].measured_count, 4);
    assert.equal(summary.categories[1].coverage, 'unavailable');
    assert.equal(summary.categories[1].total, null);
    assert.equal(summary.affects_fabrication_gate, false);
    assert.equal(summary.reference_checks[0].layers[0].samples, undefined);
    assert.equal(summary.reference_checks[0].total_candidates, 243);
    assert.equal(summary.reference_checks[0].automatic_reroute_required, false);
    const before = calls.length;
    assert.equal((await client.callTool({name: 'compare_jlcdfm', arguments: {project_id, include_samples: true}})).isError, true);
    assert.equal(calls.length, before);
    const detail = unpack(await client.callTool({name: 'compare_jlcdfm', arguments: {project_id, category_id: 'slot_width', include_samples: true}}));
    assert.equal(detail.categories.length, 1);
    assert.equal(detail.categories[0].layers[0].samples[0].value_mm, 0.6);
    const reference = unpack(await client.callTool({name: 'compare_jlcdfm', arguments: {project_id, category_id: 'mask_region_clearance', include_samples: true}}));
    assert.equal(reference.categories.length, 0);
    assert.equal(reference.reference_checks[0].classification, 'reference_geometry_only');
    assert.equal(reference.reference_checks[0].layers[0].samples[0].value_mm, 0.05);
    assert.equal((await client.callTool({name: 'compare_jlcdfm', arguments: {project_id, category_id: 'missing'}})).isError, true);
    assert.ok(calls.every(c => c.method === 'GET' && c.path === '/api/v1/projects/profile%2Fone/board/dfm-comparison'));
  } finally {
    await client.close();
    await new Promise(resolve => server.close(resolve));
  }
});
