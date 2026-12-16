// Exercise the installed application, its bundled server and the shared project database.
import { checkSchematicTools } from './check-schematic-tools.mjs';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtemp, rm } from 'node:fs/promises';
import { createInterface } from 'node:readline';
import os from 'node:os';
import path from 'node:path';
import { _electron as electron, expect } from '@playwright/test';

import { checkDesktopAnalysis } from './check-desktop-analysis.mjs';
import { checkCodexMcp } from './check-codex-mcp.mjs';

const [executablePath, sample] = process.argv.slice(2);
const temp = await mkdtemp(path.join(os.tmpdir(), 'air-eda-desktop-'));
let app;
let address;

async function launch() {
  app = await electron.launch({
    executablePath, args: [`--user-data-dir=${path.join(temp, 'profile')}`],
    env: { ...process.env, AIR_EDA_DATA_DIR: path.join(temp, 'projects'), AIR_EDA_API_PORT: '0' },
    timeout: 90000,
  });
  const page = await app.firstWindow({ timeout: 90000 });
  await page.waitForURL(/^http:\/\/127\.0\.0\.1:\d+\//);
  address = new URL(page.url()).origin;
  assert.equal(await page.evaluate(() => typeof window.require), 'undefined');
  return page;
}

async function stop() {
  // Closing the last window should stop the app and free the server socket.
  const closed = app.waitForEvent('close');
  await app.evaluate(({ BrowserWindow }) => { BrowserWindow.getAllWindows()[0].close(); });
  await closed;
  app = undefined;
  await expect.poll(() => fetch(address + '/health').then(() => false, () => true)).toBe(true);
}

async function checkBundledMcp(projectId) {
  // Capture the actual menu action without changing the user's clipboard.
  const copied = await app.evaluate(({ Menu, clipboard }) => {
    let text;
    const write = clipboard.writeText;
    try {
      clipboard.writeText = value => { text = value; };
      Menu.getApplicationMenu().getMenuItemById('copy-mcp-json').click();
      const json = JSON.parse(text);
      Menu.getApplicationMenu().getMenuItemById('copy-mcp-toml').click();
      return { json, toml: text };
    } finally { clipboard.writeText = write; }
  });
  if (process.env.AIR_EDA_CODEX_EXECUTABLE) {
    await checkCodexMcp(process.env.AIR_EDA_CODEX_EXECUTABLE, copied.toml, temp, projectId);
    const saved = await (await fetch(address + '/api/v1/projects/codex-desktop-test')).json();
    assert.equal(saved.id, 'codex-desktop-test');
  }
  const { command, args, env } = copied.json.mcpServers['air-eda-local'];
  assert.equal(env.AIR_EDA_API_BASE, address);
  assert.ok(copied.toml.includes('command = ' + JSON.stringify(command)));
  assert.ok(copied.toml.includes('args = ' + JSON.stringify(args)));
  const isolated = Object.fromEntries(Object.entries(process.env)
    .filter(([key]) => !['PATH', 'NODE_PATH', 'NODE_OPTIONS'].includes(key.toUpperCase())));
  const child = spawn(command, args, {
    env: { ...isolated, PATH: temp, ...env }, cwd: temp, stdio: ['pipe', 'pipe', 'inherit'],
  });
  const exited = once(child, 'exit');
  const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  const timeout = setTimeout(() => child.kill(), 45000);
  let id = 0;
  const send = message => child.stdin.write(JSON.stringify({ jsonrpc: '2.0', ...message }) + '\n');
  async function rpc(method, params) {
    send({ id: ++id, method, params });
    for (;;) {
      const line = await lines.next();
      assert.ok(!line.done, 'Bundled MCP exited before replying to ' + method);
      const reply = JSON.parse(line.value);
      if (reply.id !== id) continue;
      assert.ok(!reply.error, JSON.stringify(reply.error));
      return reply.result;
    }
  }
  async function call(name, args = {}) {
    const result = await rpc('tools/call', { name, arguments: args });
    assert.ok(!result.isError, result.content[0]?.text);
    return result.content;
  }
  try {
    const hello = await rpc('initialize', { protocolVersion: '2025-06-18', capabilities: {},
      clientInfo: { name: 'desktop-install-test', version: '1' } });
    assert.equal(hello.serverInfo.name, 'air-eda');
    send({ method: 'notifications/initialized' });
    assert.ok((await rpc('tools/list', {})).tools.some(tool => tool.name === 'search_library'));
    assert.ok((await call('list_projects'))[0].text.includes(projectId));
    const part = JSON.parse((await call('get_library_part', { component_id: 'device_r' }))[0].text);
    assert.equal(part.symbol.pins.length, 2);
    const drawing = await call('render_schematic', { project_id: projectId, max_dimension: 256 });
    assert.ok(drawing.some(item => item.type === 'image' && item.mimeType === 'image/png'));
    const created = JSON.parse((await call('ensure_project', { project_id: 'desktop-mcp-test' }))[0].text);
    assert.equal(created.id, 'desktop-mcp-test');
    const stored = await (await fetch(address + '/api/v1/projects/desktop-mcp-test')).json();
    assert.equal(stored.id, created.id);
    assert.equal(stored.design_rules.jlcdfm_assembly_checks, true);
    const uiProject = await (await fetch(address + '/api/v1/projects/' + encodeURIComponent(projectId))).json();
    assert.equal(uiProject.design_rules.jlcdfm_assembly_checks, true);

    const project = { project_id: created.id };
    const component = { ...project, id: 'r1', refdes: 'R1', value: '1k', footprint_ref: part.footprint.name };
    const rejected = await rpc('tools/call', { name: 'add_component', arguments: { ...component, symbol_ref: 'Device:R' } });
    assert.equal(rejected.isError, true);
    assert.match(rejected.content[0].text, /search_library/);
    await call('add_component', { ...component, symbol_ref: part.id });
    await call('arrange_schematic', project);
    const { sheet } = JSON.parse((await call('get_schematic_sheet', project))[0].text);
    assert.equal(sheet.symbols.r1.pins.length, 2);

    await call('update_design_rules_config', { ...project, config: { jlcdfm_assembly_checks: false } });
    await call('save_project', project);
    await call('load_project', project);
    await call('ensure_project', project);
    const rules = JSON.parse((await call('get_design_rules_config', project))[0].text);
    assert.equal(rules.jlcdfm_assembly_checks, false);
  } finally {
    child.stdin.end();
    try { await exited; } finally { clearTimeout(timeout); }
  }
}

try {
  let page = await launch();
  const dashboard = page.getByRole('main');
  const version = await app.evaluate(({ app }) => app.getVersion());
  const versionButton = page.getByRole('button', { name: new RegExp('^v' + version.replaceAll('.', '\\.')) });
  await expect(versionButton).toBeVisible();
  const account = dashboard.getByRole('region', { name: 'アカウント' });
  await expect(account).toContainText('ゲスト');
  await expect(account.getByRole('button', { name: 'ログイン', exact: true })).toBeVisible();
  await expect(dashboard.getByRole('heading', { name: 'ローカルプロジェクト' })).toBeVisible();
  await expect(dashboard).toHaveCSS('background-color', 'rgb(250, 251, 250)');
  await expect(dashboard).toHaveCSS('color', 'rgb(32, 43, 39)');
  await expect(dashboard.getByRole('button', { name: 'サンプルを開く' })).toBeVisible();
  await expect(dashboard.getByRole('button', { name: '新規プロジェクト', exact: true })).toHaveCount(1);
  await dashboard.getByRole('button', { name: '設定', exact: true }).click();
  const settings = page.getByRole('dialog', { name: '設定' });
  const language = page.locator('.display-language-select select');
  const menuLabels = () => app.evaluate(({ Menu }) => Menu.getApplicationMenu().items.flatMap(
    group => [group.label, ...(group.submenu?.items ?? []).map(item => item.label)]
  ));
  await language.selectOption('en');
  await expect.poll(menuLabels).toEqual(expect.arrayContaining(['File', 'Edit', 'Copy', 'Undo']));
  await language.selectOption('zh-CN');
  await expect.poll(menuLabels).toEqual(expect.arrayContaining(['文件', '编辑', '复制', '撤销']));
  await language.selectOption('zh-TW');
  await expect.poll(menuLabels).toEqual(expect.arrayContaining(['檔案', '編輯', '複製', '復原']));
  await language.selectOption('ja');
  await expect.poll(menuLabels).toEqual(expect.arrayContaining(['ファイル', '編集', 'コピー', '元に戻す']));
  await expect(settings.getByLabel('白磁色と深緑')).toBeChecked();
  await settings.getByLabel('グラファイトと銅色').check();
  await expect(dashboard).toHaveCSS('background-color', 'rgb(36, 38, 40)');
  await expect(settings).toHaveCSS('color-scheme', 'dark');
  await settings.getByRole('button', { name: '閉じる' }).click();
  const catalog = await (await fetch(address + '/api/v1/components?limit=1000')).json();
  const partsById = new Map(catalog.components.map(part => [part.id, part]));
  const registry = await (await fetch(address + '/api/v1/local-library/registry')).json();
  assert.equal(registry.families.starter, true);
  assert.equal(registry.families.Device, true);
  assert.equal(partsById.get('device_ammeter_ac')?.name, 'Device:Ammeter_AC');
  for (const id of ['connector_generic_conn_01x02', 'device_c', 'device_led', 'device_r']) {
    const part = partsById.get(id);
    assert.ok(part, id);
    const geometry = await (await fetch(address + '/api/v1/footprints/geometry?ref=' +
      encodeURIComponent(part.footprint))).json();
    assert.deepEqual(geometry.pads.map(pad => pad.pin).sort(), ['1', '2']);
    assert.equal(part.pin_count, 2);
  }
  // The selection filter and the tool palette must both work in a short window.
  await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].setContentSize(1000, 650));
  await page.getByRole('button', { name: '新規プロジェクト' }).click();
  await page.getByLabel('プロジェクト名').fill('Starter library test');
  await page.getByRole('button', { name: '新規作成' }).click();
  await page.getByRole('button', { name: /^(回路図|Schematic)$/ }).click();
  await checkSchematicTools(page);
  await page.getByRole('button', { name: /^(Add parts|部品を追加)$/ }).click();
  await page.locator('#library-global-search').fill('Device:R');
  // Hold the cursor preview's request until after the drop to exercise a fast placement.
  let releaseGraphic;
  const graphicGate = new Promise(resolve => { releaseGraphic = resolve; });
  const graphicUrl = '**/library/components/device_r';
  await page.route(graphicUrl, async route => {
    await graphicGate;
    await route.continue();
  });
  const graphicRequested = page.waitForRequest(graphicUrl);
  await page.locator('.library-browser-row').filter({ has: page.getByText('Device:R', { exact: true }) }).click();
  await graphicRequested;
  await page.getByRole('img', { name: /^(Schematic canvas|回路図キャンバス)$/ }).click({ position: { x: 250, y: 160 } });
  releaseGraphic();
  await expect(page.locator('.comp-ref')).toHaveText('R1');
  await page.unroute(graphicUrl);
  const projectId = new URL(page.url()).searchParams.get('project');
  assert.ok(projectId);
  const projectUrl = address + '/api/v1/projects/' + encodeURIComponent(projectId);
  await expect.poll(async () => {
    const project = await (await fetch(projectUrl)).json();
    return project.schematic.components[0]?.footprint_ref;
  }).toBe('Resistor_SMD:R_0603_1608Metric');
  const sync = await fetch(projectUrl + '/board/sync-from-schematic', {
    method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ apply: true }),
  });
  assert.equal(sync.status, 200);
  const { pads } = await (await fetch(projectUrl + '/board/pads')).json();
  assert.equal(pads.length, 2);
  await expect(versionButton).toBeVisible();
  await versionButton.click();
  const about = page.getByRole('dialog', { name: 'AIR-eda アップデート' });
  await expect(about).toContainText('AIR-eda');
  await expect(about).toContainText('v' + version);
  await about.getByRole('button', { name: '閉じる' }).click();
  await checkBundledMcp(projectId);
  await page.goto(address);
  await page.getByLabel('プロジェクトZIPを開く').setInputFiles(sample);
  const name = 'RC ローパスフィルタ';
  await expect(page.getByRole('heading', { name, exact: true })).toBeVisible();
  await page.getByRole('button', { name: /^(回路図|Schematic)$/ }).click();
  await expect(page.locator('.comp-ref')).toHaveCount(6);
  await stop();
  page = await launch();
  await expect(page.getByRole('main')).toHaveCSS('background-color', 'rgb(36, 38, 40)');
  await page.getByRole('button', { name: '設定', exact: true }).click();
  await expect(page.getByLabel('グラファイトと銅色')).toBeChecked();
  await page.getByLabel('白磁色と深緑').check();
  await expect(page.getByRole('main')).toHaveCSS('background-color', 'rgb(250, 251, 250)');
  await page.getByRole('button', { name: '閉じる' }).click();
  await page.getByRole('button', { name, exact: true }).click();
  await page.getByRole('button', { name: 'PCB', exact: true }).click();
  await expect(page.locator('.pcb-part-body')).toHaveCount(6);
  await checkDesktopAnalysis(page);
  await stop();
  console.log('Installed desktop application reopened the saved RC project after a full restart.');
} finally {
  if (app) await app.close();
  await rm(temp, { recursive: true, force: true });
}
