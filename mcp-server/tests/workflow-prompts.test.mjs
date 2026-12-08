import assert from 'node:assert/strict';
import { test } from 'node:test';
import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';

// Raw JSON-RPC over stdio, as in skills.test.mjs: pins what a host sees.
function connect() {
  const child = spawn(process.execPath, [fileURLToPath(new URL('../dist/index.js', import.meta.url))], {
    stdio: ['pipe', 'pipe', 'ignore'],
  });
  let buffer = '';
  let nextId = 0;
  const waiters = new Map();
  child.stdout.on('data', (chunk) => {
    buffer += chunk;
    let newline;
    while ((newline = buffer.indexOf('\n')) >= 0) {
      const message = JSON.parse(buffer.slice(0, newline));
      buffer = buffer.slice(newline + 1);
      waiters.get(message.id)?.(message);
    }
  });
  const rpc = (method, params = {}) => new Promise((resolve) => {
    const id = ++nextId;
    waiters.set(id, resolve);
    child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n');
  });
  return { rpc, notify: (method) => child.stdin.write(JSON.stringify({ jsonrpc: '2.0', method }) + '\n'), close: () => child.kill() };
}

const SKILL = 'skill://air-eda-board-workflow/SKILL.md';

test('the staged board workflow reaches hosts as instructions, a skill and prompts', async () => {
  const { rpc, notify, close } = connect();
  try {
    const init = await rpc('initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'prompts-test', version: '1' } });
    notify('notifications/initialized');
    assert.ok(init.result.capabilities.prompts, 'prompts capability is declared');
    assert.match(init.result.instructions, /six gated stages/);
    assert.ok(init.result.instructions.includes(SKILL));

    const { skills } = (await rpc('skills/list')).result;
    const workflow = skills.find((s) => s.uri === SKILL);
    assert.ok(workflow, 'workflow skill is listed');
    const referenced = [...(await rpc('resources/read', { uri: SKILL })).result.contents[0].text.matchAll(/\]\((references\/[^)]+)\)/g)].map((m) => m[1]);
    assert.ok(referenced.length >= 2);
    for (const path of referenced) {
      assert.ok(workflow.resources.some((r) => r.uri === `skill://air-eda-board-workflow/${path}`), `${path} is served`);
    }
    // Every skill the workflow names exists.
    const body = (await rpc('resources/read', { uri: SKILL })).result.contents[0].text;
    for (const uri of body.match(/skill:\/\/[a-z0-9-]+\/SKILL\.md/g)) {
      assert.ok(skills.some((s) => s.uri === uri), `${uri} exists`);
    }

    const { tools } = (await rpc('tools/list')).result;
    const stageTool = tools.find((t) => t.name === 'get_design_stage');
    assert.ok(stageTool, 'get_design_stage is listed');
    assert.deepEqual(stageTool.inputSchema.properties.stage.enum, ['schematic', 'rules', 'placement', 'fanout', 'routing', 'release']);
    assert.equal(stageTool.annotations.readOnlyHint, true);
    const fanoutTool = tools.find((t) => t.name === 'plan_bga_fanout');
    assert.ok(fanoutTool, 'plan_bga_fanout is listed');
    assert.deepEqual(fanoutTool.inputSchema.properties.style.enum, ['auto', 'dogbone', 'via_in_pad']);
    assert.deepEqual(fanoutTool.inputSchema.required.sort(), ['project_id', 'refdes']);
    assert.equal(fanoutTool.annotations.readOnlyHint, true);
    const fanoutRef = (await rpc('resources/read', { uri: 'skill://air-eda-board-workflow/references/bga-fanout.md' })).result.contents[0].text;
    assert.ok(fanoutRef.includes('plan_bga_fanout'), 'the fanout reference names the planner');
    const constraintsTool = tools.find((t) => t.name === 'preview_mechanical_constraints');
    assert.ok(constraintsTool, 'preview_mechanical_constraints is listed');
    assert.equal(constraintsTool.annotations.readOnlyHint, true);
    assert.deepEqual(constraintsTool.inputSchema.required, ['project_id']);
    assert.ok(constraintsTool.description.includes('apply_board_candidate'));
    const board3d = tools.find((t) => t.name === 'export_board_3d');
    assert.ok(board3d, 'export_board_3d is listed');
    assert.deepEqual(board3d.inputSchema.required.sort(), ['output_dir', 'project_id']);
    assert.equal(board3d.inputSchema.properties.include_vias.default, false);
    assert.equal(board3d.inputSchema.properties.overwrite.default, false);
    assert.ok(board3d.description.includes('"unknown": do not use for clearance'), 'placeholder heights are flagged');
    assert.ok(board3d.description.includes('preview_footprint_model'), 'export points at attaching a missing model');

    const previewModel = tools.find((t) => t.name === 'preview_footprint_model');
    const contribute = tools.find((t) => t.name === 'contribute_footprint_model');
    assert.ok(previewModel && contribute, 'footprint model tools are listed');
    assert.equal(previewModel.annotations.readOnlyHint, true);
    assert.equal(contribute.annotations.openWorldHint, true, 'contributing publishes to every user');
    assert.deepEqual(previewModel.inputSchema.required.sort(), ['part', 'project_id']);
    assert.deepEqual(previewModel.inputSchema.properties.license.enum,
      ['self-made', 'CC0-1.0', 'CC-BY-4.0', 'CC-BY-SA-4.0', 'KiCad-libraries', 'manufacturer-redistributable']);
    assert.ok(contribute.description.includes('Ask the user before contributing'));
    const naming = tools.find((t) => t.name === 'set_footprint_library_name');
    assert.deepEqual(naming.inputSchema.required.sort(), ['footprint_name', 'parts', 'project_id']);
    const removal = tools.find((t) => t.name === 'remove_footprint_model');
    assert.equal(removal.annotations.destructiveHint, true);
    assert.ok(tools.find((t) => t.name === 'list_footprint_models'));

    const { prompts } = (await rpc('prompts/list')).result;
    const names = prompts.map((p) => p.name).sort();
    assert.deepEqual(names, ['continue-board-design', 'design-new-board', 'review-board-readiness']);
    const create = prompts.find((p) => p.name === 'design-new-board');
    assert.deepEqual(create.arguments.map((a) => [a.name, a.required]), [['project_id', true], ['goal', true]]);

    const got = (await rpc('prompts/get', { name: 'design-new-board', arguments: { project_id: 'led-blinker', goal: 'USB-C LED board' } })).result;
    const [message] = got.messages;
    assert.equal(message.role, 'user');
    assert.ok(message.content.text.includes('led-blinker'));
    assert.ok(message.content.text.includes('USB-C LED board'));
    assert.ok(message.content.text.includes(SKILL));

    const review = (await rpc('prompts/get', { name: 'review-board-readiness', arguments: { project_id: 'p1' } })).result;
    assert.match(review.messages[0].content.text, /設計は変更しないでください/);

    const missing = await rpc('prompts/get', { name: 'design-new-board', arguments: { project_id: 'p1' } });
    assert.ok(missing.error, 'a required argument is enforced');
  } finally {
    close();
  }
});
