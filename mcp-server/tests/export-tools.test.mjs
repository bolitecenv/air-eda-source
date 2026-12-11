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

test('export_gerber output_dir writes files, export_placement forwards target, and resolve_jlcpcb_orientations posts body', async () => {
  const calls = [];
  const server = createServer(async (req, res) => {
    let raw = '';
    for await (const chunk of req) raw += chunk;
    calls.push({ url: req.url, method: req.method, body: raw ? JSON.parse(raw) : null });
    res.setHeader('content-type', 'application/json');
    if (req.url.includes('/export/gerber')) {
      res.end(JSON.stringify({
        files: {
          'demo-Edge_Cuts.gm1': '%FSLAX44Y44*%\nM02*\n',
          'demo-F_Cu.gtl': '%FSLAX44Y44*%\nM02*\n',
        },
        release_eligible: true,
        blocking_issues: [],
      }));
    } else if (req.url.includes('/export/placement')) {
      res.end(JSON.stringify({
        filename: 'demo-CPL-JLCPCB.csv',
        content: 'Designator,Mid X,Mid Y,Layer,Rotation\r\nU1,10.0000,10.0000,Top,270.00\r\n',
        schema_version: 2,
        coordinate_system: { target: 'jlcpcb' },
      }));
    } else if (req.url.includes('/pcba-check')) {
      res.end(JSON.stringify({
        project_id: 'demo',
        profile: 'jlcpcb_standard',
        applicable: true,
        summary: { errors: 0, warnings: 1, info: 0, assembled_count: 10 },
        issues: [{ code: 'PCBA_POLARIZED_ORIENTATION_UNVERIFIED', severity: 'warning' }],
      }));
    } else if (req.url.includes('/sourcing/resolve-orientations')) {
      res.end(JSON.stringify({
        project_id: 'demo',
        matched_count: 1,
        applied_to_reviews: true,
        results: [{ candidate_id: 'C7519', offset_deg: 270 }],
      }));
    } else {
      res.end(JSON.stringify({}));
    }
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const outDir = await mkdtemp(join(tmpdir(), 'air-eda-gerber-mcp-'));
  const client = new Client({ name: 'export-tools-test', version: '1' });
  const transport = new StdioClientTransport({
    command: process.execPath,
    args: [fileURLToPath(new URL('../dist/index.js', import.meta.url))],
    env: { ...process.env, AIR_EDA_API_BASE: `http://127.0.0.1:${server.address().port}` },
    stderr: 'pipe',
  });

  try {
    await client.connect(transport);

    const gerberNoDir = await client.callTool({
      name: 'export_gerber',
      arguments: { project_id: 'demo' },
    });
    const parsedNoDir = JSON.parse(gerberNoDir.content[0].text);
    assert.equal(parsedNoDir.output_dir, undefined);
    assert.equal(parsedNoDir.files['demo-Edge_Cuts.gm1'], '19 bytes');

    const gerberWithDir = await client.callTool({
      name: 'export_gerber',
      arguments: { project_id: 'demo', output_dir: outDir },
    });
    const parsedWithDir = JSON.parse(gerberWithDir.content[0].text);
    assert.equal(parsedWithDir.output_dir, outDir);
    assert.equal(
      await readFile(join(outDir, 'demo-Edge_Cuts.gm1'), 'utf8'),
      '%FSLAX44Y44*%\nM02*\n',
    );
    assert.equal(
      await readFile(join(outDir, 'demo-F_Cu.gtl'), 'utf8'),
      '%FSLAX44Y44*%\nM02*\n',
    );

    const placement = await client.callTool({
      name: 'export_placement',
      arguments: { project_id: 'demo', target: 'jlcpcb', flatten_refdes: true },
    });
    assert.equal(JSON.parse(placement.content[0].text).filename, 'demo-CPL-JLCPCB.csv');
    const placementUrl = new URL(calls.at(-1).url, 'http://local');
    assert.equal(placementUrl.searchParams.get('target'), 'jlcpcb');
    assert.equal(placementUrl.searchParams.get('flatten_refdes'), 'true');

    const resolved = await client.callTool({
      name: 'resolve_jlcpcb_orientations',
      arguments: { project_id: 'demo', refresh: true, apply_to_reviews: true, lcsc_ids: ['C7519'] },
    });
    assert.equal(JSON.parse(resolved.content[0].text).matched_count, 1);
    assert.equal(calls.at(-1).method, 'POST');
    assert.deepEqual(calls.at(-1).body, {
      refresh: true,
      apply_to_reviews: true,
      lcsc_ids: ['C7519'],
    });

    const pcba = await client.callTool({
      name: 'run_pcba_check',
      arguments: { project_id: 'demo', profile: 'jlcpcb_standard' },
    });
    const pcbaJson = JSON.parse(pcba.content[0].text);
    assert.equal(pcbaJson.profile, 'jlcpcb_standard');
    assert.equal(pcbaJson.summary.warnings, 1);
    assert.equal(new URL(calls.at(-1).url, 'http://local').searchParams.get('profile'), 'jlcpcb_standard');
  } finally {
    await client.close();
    server.closeAllConnections();
    await new Promise((r) => server.close(r));
    await rm(outDir, { recursive: true, force: true });
  }
});
