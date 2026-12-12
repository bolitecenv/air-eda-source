import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { fileURLToPath } from 'node:url';
import { Client } from '@modelcontextprotocol/client';
import { StdioClientTransport } from '@modelcontextprotocol/client/stdio';

test('atomic net batch and asynchronous routing expose compact, complete evidence', async () => {
  const calls = [];
  const server = createServer(async (req, res) => {
    let raw = '';
    for await (const chunk of req) raw += chunk;
    calls.push({ method: req.method, path: req.url, body: raw ? JSON.parse(raw) : null });
    res.setHeader('content-type', 'application/json');
    if (req.url.endsWith('/modules/module-top/layout')) {
      res.end(JSON.stringify({ id: 'test', schematic: { large: 'omitted' } }));
    } else if (req.url.endsWith('/schematic/connect-nets')) {
      res.end(JSON.stringify({ applied_changeset_id: 'batch-1', project: { large: 'omitted' } }));
    } else if (req.url.endsWith('/validation')) {
      res.end(JSON.stringify({ report: { issues: [{ code: 'TEST_WARNING', severity: 'warning', message: 'Keep this evidence', location: { pin: 'r1:1' } }] } }));
    } else if (req.url.endsWith('/autoroute/progress')) {
      res.end(JSON.stringify({ running: false, status: 'done', routed: 49, total_conns: 50, partial_traces: [1, 2], partial_vias: [3] }));
    } else if (req.url.endsWith('/autoroute')) {
      res.statusCode = 202;
      res.end(JSON.stringify({ started: true }));
    } else if (req.url.endsWith('/board/changeset-preview')) {
      res.end(JSON.stringify({safe_to_apply:true,new_issue_count:0,regression_issue_count:0}));
    } else if (
      req.url.endsWith('/board/move-parts') ||
      req.url.endsWith('/board/place-near-pin') ||
      req.url.endsWith('/board/align-parts') ||
      req.url.endsWith('/board/snap-to-edge') ||
      req.url.endsWith('/board/reflow-into-outline') ||
      req.url.endsWith('/board/move-refdes') ||
      req.url.endsWith('/board/auto-place-silkscreen')
    ) {
      res.end(JSON.stringify({ ok: true, applied: 1, moved: [] }));
    } else if (req.url.startsWith('/api/v1/projects/test/board/render')) {
      res.end(JSON.stringify({ svg: '<svg/>', width: 100, height: 100 }));
    } else if (req.url.endsWith('/board/sync-from-schematic')) {
      res.end(JSON.stringify({ added: 0, kept: 1, removed: 0, traces_pruned: 0, applied: false,
        board: { parts: [{ id: 'u1', footprint_ref: 'manufacturer' }], traces: Array.from({length:400}, (_,i)=>({id:`t${i}`})), vias: [] } }));
    } else if (req.url === '/api/v1/projects/test') {
      res.end(JSON.stringify({board: {parts: [{id:'u1',footprint_ref:'generic'}]}}));
    } else if (req.url.endsWith('/load') || req.url.endsWith('/ensure')) {
      res.end(JSON.stringify({ id: 'test', name: 'Test', board: { parts: [{ id: 'u1' }], traces: Array.from({ length: 400 }, (_, i) => ({ id: `t${i}`, layer: 'front_copper' })), vias: [{ id: 'v1' }] }, schematic: { large: 'retained on demand' } }));
    } else { res.statusCode = 404; res.end('{}'); }
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const client = new Client({ name: 'agent-workflow-test', version: '1' });
  const transport = new StdioClientTransport({
    command: process.execPath,
    args: [fileURLToPath(new URL('../dist/index.js', import.meta.url))],
    env: { ...process.env, AIR_EDA_API_BASE: `http://127.0.0.1:${server.address().port}` },
    stderr: 'pipe',
  });
  try {
    await client.connect(transport);
    const nets = Array.from({ length: 50 }, (_, i) => ({ net_name: `N${i}`, pins: [`r${i}:1`, `r${i}:2`], style: 'label' }));
    const result = await client.callTool({ name: 'connect_nets', arguments: { project_id: 'test', nets } });
    assert.equal(result.isError, undefined);
    const text = result.content[0].text;
    assert.equal(text, JSON.stringify(JSON.parse(text)), 'wire format is lossless compact JSON');
    assert.equal(JSON.parse(text).connected_nets, 50);
    assert.deepEqual(JSON.parse(text).validation.issues[0].location, { pin: 'r1:1' });
    assert.deepEqual(calls.map(c => c.method), ['POST', 'GET']);
    assert.deepEqual(calls[0].body, { nets });
    assert.equal(calls[1].path, '/api/v1/projects/test/validation');
    await client.callTool({ name: 'auto_route', arguments: { project_id: 'test', run_async: true } });
    assert.equal(calls[2].body.max_iterations, 1);
    assert.equal(calls[2].body.run_async, true);
    const progress = await client.callTool({ name: 'get_route_progress', arguments: { project_id: 'test' } });
    assert.deepEqual(JSON.parse(progress.content[0].text), { running: false, status: 'done', routed: 49, total_conns: 50 });
    const loaded = await client.callTool({ name: 'load_project', arguments: { project_id: 'test' } });
    assert.deepEqual(JSON.parse(loaded.content[0].text), { id: 'test', name: 'Test', loaded: true, board: { parts: 1, traces: 400, vias: 1 } });
    assert.ok(loaded.content[0].text.length < 200);
    const complete = await client.callTool({ name: 'load_project', arguments: { project_id: 'test', include_project: true } });
    assert.equal(JSON.parse(complete.content[0].text).board.traces.length, 400);
    assert.equal(JSON.parse(complete.content[0].text).schematic.large, 'retained on demand');
    const synced = await client.callTool({name:'sync_board_from_schematic',arguments:{project_id:'test',apply:false}});
    const sync = JSON.parse(synced.content[0].text);
    assert.equal(sync.board,undefined);
    assert.deepEqual(sync.changed_parts,[{id:'u1',footprint_ref:'manufacturer'}]);
    assert.equal(sync.board_counts.traces,400);
    assert.ok(synced.content[0].text.length<400);
    assert.equal(calls.at(-1).body.apply,false);
    const fullSync = await client.callTool({name:'sync_board_from_schematic',arguments:{project_id:'test',apply:false,include_board:true}});
    assert.equal(JSON.parse(fullSync.content[0].text).board.traces.length,400);
    const legend={op:'add_trace',trace:{id:'legend-1',layer:'front_silkscreen',width:2,x1:10,y1:10,x2:20,y2:10}};
    const preview = await client.callTool({name:'preview_board_changeset',arguments:{project_id:'test',operations:[legend]}});
    assert.ok(!preview.isError);
    assert.equal(JSON.parse(preview.content[0].text).safe_to_apply,true);
    assert.deepEqual(calls.at(-1).body.operations,[legend]);
    const policy={op:'set_board_silkscreen_policy',policy:{min_line_width:1.5,mask_clearance:1.5,edge_clearance:2}};
    const policyPreview=await client.callTool({name:'preview_board_changeset',arguments:{project_id:'test',operations:[policy]}});
    assert.ok(!policyPreview.isError);
    assert.deepEqual(calls.at(-1).body.operations,[policy]);
    const ensured=await client.callTool({name:'ensure_project',arguments:{project_id:'test'}});
    assert.deepEqual(JSON.parse(ensured.content[0].text),{id:'test',name:'Test',ensured:true,board:{parts:1,traces:400,vias:1}});
    const fullEnsure=await client.callTool({name:'ensure_project',arguments:{project_id:'test',include_project:true}});
    assert.equal(JSON.parse(fullEnsure.content[0].text).board.traces.length,400);

    const moved = await client.callTool({ name: 'patch_module_layout', arguments: {
      project_id: 'test', module_id: 'module-top', components: { u1: { x: 400, y: 100 } },
    } });
    assert.ok(!moved.isError);
    assert.deepEqual(calls.at(-3), { method: 'POST', path: '/api/v1/projects/test/modules/module-top/layout',
      body: { merge: true, components: { u1: { x: 400, y: 100 } } } });
    assert.equal(JSON.parse(moved.content[0].text).validation.module.warnings, 1);
    assert.ok(!moved.content[0].text.includes('large'));
    const count = calls.length;
    const legacy = await client.callTool({ name: 'patch_module_layout', arguments: {
      project_id: 'test', module_id: 'module-top', routes: {},
    } });
    assert.equal(legacy.isError, true);
    assert.equal(calls.length, count, 'legacy routing fails before any write');

    const localGroups = [
      { net_name: '+3V3', pins: ['u1:8', 'c1:1'] },
      { net_name: '+3V3', pins: ['u2:8', 'c2:1'] },
    ];
    const grouped = await client.callTool({ name: 'connect_nets', arguments: {
      project_id: 'test', nets: localGroups,
    } });
    assert.ok(!grouped.isError);
    assert.deepEqual(calls.at(-2).body, {
      nets: localGroups.map(group => ({ ...group, style: 'wire' })),
    }, 'same-name local groups retain separate wire requests, not one global chain or per-pin labels');

    const batchMoved = await client.callTool({
      name: 'move_parts',
      arguments: { project_id: 'test', parts: [{ part_id: 'c1', center_x: 100, center_y: 120, rotation: 90 }], preview: true },
    });
    assert.ok(!batchMoved.isError);
    assert.equal(calls.at(-1).path, '/api/v1/projects/test/board/move-parts');
    assert.equal(calls.at(-1).body.preview, true);

    const rendered = await client.callTool({
      name: 'render_board',
      arguments: { project_id: 'test', show_ratsnest: true, show_courtyards: true, exclude_power_ratsnest: true },
    });
    assert.ok(!rendered.isError);
    assert.equal(calls.at(-1).path, '/api/v1/projects/test/board/render?show_ratsnest=true&show_courtyards=true&exclude_power_ratsnest=true');

    for (const [name, args, suffix] of [
      ['move_part', { project_id: 'test', part_id: 'u1', center_x: 50, center_y: 60 }, '/board/move-parts'],
      ['place_near_pin', { project_id: 'test', part_id: 'c1', target_part_id: 'u1', target_pin: '1' }, '/board/place-near-pin'],
      ['align_parts', { project_id: 'test', part_ids: ['r1', 'r2'], axis: 'y' }, '/board/align-parts'],
      ['snap_to_edge', { project_id: 'test', part_id: 'j1', edge: 'left', overhang_mm: 1.0 }, '/board/snap-to-edge'],
      ['reflow_parts_into_outline', { project_id: 'test', margin_mm: 0.5 }, '/board/reflow-into-outline'],
      ['move_refdes', { project_id: 'test', part_id: 'j5', x: 100, y: 350 }, '/board/move-refdes'],
      ['auto_place_silkscreen', { project_id: 'test', preview: true }, '/board/auto-place-silkscreen'],
    ]) {
      const r = await client.callTool({ name, arguments: args });
      assert.ok(!r.isError, `${name} should succeed`);
      assert.ok(calls.at(-1).path.endsWith(suffix));
    }

  } finally {
    await client.close();
    server.closeAllConnections();
    await new Promise(resolve => server.close(resolve));
  }
});
