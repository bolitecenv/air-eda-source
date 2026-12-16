// Real browser, API and SQLite store. Run from frontend/web after build:oss.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtemp, readdir, readFile, rm } from 'node:fs/promises';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { chromium, expect } from '@playwright/test';
import { preview } from 'vite';
import { checkLibraryManager } from './check-library-manager.mjs';
import { verifyProjectCompatibility } from './archive-compatibility.mjs';
import { verifyBuild } from './wasm-build-id.mjs';

const embedded = process.argv.includes('--embedded');
const [binaryPath, rcSample, airSample, ringSample] = process.argv.slice(2).filter(arg => !['--embedded', '--verify-cloud'].includes(arg));
const binary = path.resolve(binaryPath);
const data = await mkdtemp(path.join(os.tmpdir(), 'air-oss-projects-'));
const portProbe = net.createServer();
portProbe.listen(0, '127.0.0.1');
await once(portProbe, 'listening');
const port = portProbe.address().port;
await new Promise(resolve => portProbe.close(resolve));
const api = `http://127.0.0.1:${port}`;
let server, ui, browser;

async function startApi() {
  // Deliberately do not inherit Stripe, OAuth, workspace settings or .env files.
  server = spawn(binary, embedded ? ['--no-browser'] : [], {
    cwd: data,
    env: { PATH: process.env.PATH, ...(process.platform === 'win32' ? { SystemRoot: process.env.SystemRoot } : {}), AIR_EDA_API_PORT: String(port), AIR_EDA_DATA_DIR: data },
    stdio: 'inherit',
  });
  await expect.poll(async () => {
    if (server.exitCode !== null) throw Error('OSS API exited at startup');
    return fetch(api + '/health').then(r => r.status).catch(() => 0);
  }, { timeout: 15000 }).toBe(200);
}
async function stopApi() {
  if (server && server.exitCode === null && server.signalCode === null) {
    const exited = once(server, 'exit');
    server.kill();
    await exited;
  }
}
async function post(url, body) {
  const res = await fetch(api + url, { method: 'POST',
    ...(body === undefined ? {} : { headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) }),
  });
  assert.ok(res.ok, `${url} returned ${res.status}: ${await res.clone().text()}`);
  return res.json();
}

async function checkRcSample(sampleFile, url) {
  let page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  await page.goto(url);
  await page.getByLabel('プロジェクトZIPを開く').setInputFiles(sampleFile);
  const name = 'RC ローパスフィルタ';
  await expect(page.getByRole('heading', { name, exact: true })).toBeVisible();
  const id = new URL(page.url()).searchParams.get('project');
  assert.ok(id && id !== 'rc-filter');
  const base = '/api/v1/projects/' + id;
  const read = async () => {
    const response = await fetch(api + base);
    assert.equal(response.status, 200);
    return response.json();
  };
  const original = await read();
  assert.equal(original.schematic.components.length, 6);
  assert.equal(original.schematic.nets.length, 4);
  assert.equal(original.board.parts.length, 6);
  assert.equal(original.board.traces.length, 18);
  if (embedded) {
    const { pads } = await (await fetch(api + base + '/board/pads')).json();
    const pad = pads.find(p => p.net);
    const route = await post(base + '/board/interactive-route/context', {
      x1: pad.x, y1: pad.y, x2: pad.x, y2: pad.y,
    });
    const board = await post(base + '/board/compute/context', { kind: 'autoroute' });
    const assets = await readdir('dist-oss/assets');
    for (const [kind, prefix, id] of [
      ['board', 'board-compute-', board.snapshot.engine_build],
      ['route', 'route-preview-', route.engine_build],
    ]) {
      const file = assets.find(name => name.startsWith(prefix) && name.endsWith('.wasm'));
      assert.ok(file, prefix);
      await verifyBuild(path.join('dist-oss/assets', file), id, kind);
    }
  }

  await page.getByRole('button', { name: /^(回路図|Schematic)$/ }).click();
  await expect(page.locator('.comp-ref')).toHaveCount(6);
  await page.locator('.comp-ref').filter({ hasText: /^R1$/ }).click();
  await page.keyboard.press('e');
  const properties = page.getByRole('dialog', { name: /^(プロパティ|Properties) — R1$/ });
  await expect(properties.getByLabel('値', { exact: true })).toHaveValue('2k2');
  await properties.getByLabel('値', { exact: true }).fill('4k7');
  await properties.getByRole('button', { name: '適用' }).click();
  await expect(page.locator('svg.cad-canvas')).toContainText('4k7');

  await page.getByRole('button', { name: 'PCB', exact: true }).click();
  await expect(page.locator('.pcb-part-body')).toHaveCount(6);
  await page.keyboard.press('z');
  await page.getByTitle('Draw Line', { exact: true }).click();
  await page.getByLabel('作業レイヤー', { exact: true }).selectOption('silkscreen');
  const canvas = page.locator('svg[aria-label="PCB editor"]');
  for (const point of [[210, 300], [245, 300]]) {
    const screen = await canvas.evaluate((svg, [x, y]) => {
      const p = new DOMPoint(x, y).matrixTransform(svg.getScreenCTM());
      return { x: p.x, y: p.y };
    }, point);
    await page.mouse.click(screen.x, screen.y);
  }
  await page.keyboard.press('Escape');
  const silkscreen = (board) => board.traces.filter(t => t.layer === 'front_silkscreen');
  await expect.poll(async () => silkscreen((await read()).board).length).toBe(1);
  const saved = await read();
  assert.notEqual(silkscreen(saved.board)[0].x1, silkscreen(saved.board)[0].x2);
  assert.deepEqual(saved.board.traces.filter(t => t.layer !== 'front_silkscreen'), original.board.traces);
  assert.deepEqual(saved.board.outline, original.board.outline);
  assert.deepEqual(saved.schematic.nets, original.schematic.nets);
  assert.equal(saved.schematic.components.find(c => c.refdes === 'R1').value, '4k7');

  await page.close();
  await stopApi();
  await startApi();
  page = await browser.newPage();
  await page.goto(url);
  await page.getByRole('button', { name, exact: true }).click();
  await page.getByRole('button', { name: /^(回路図|Schematic)$/ }).click();
  await expect(page.locator('svg.cad-canvas')).toContainText('4k7');
  await page.getByRole('button', { name: 'PCB', exact: true }).click();
  await expect(page.locator('.pcb-part-body')).toHaveCount(6);
  const reloaded = await read();
  assert.deepEqual(reloaded.board, saved.board);
  assert.deepEqual(reloaded.schematic, saved.schematic);
  await page.close();
  console.log('RC sample ZIP imported, edited in both editors and reopened after API restart.');
}

async function checkMetalDetector(sampleFile, name, url) {
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  try {
    await page.goto(url);
    await page.getByLabel('プロジェクトZIPを開く').setInputFiles(sampleFile);
    const heading = page.getByRole('heading', { name });
    await expect(heading).toBeVisible();
    await page.getByRole('button', { name: /^(回路図|Schematic)$/ }).click();
    await expect(page.locator('.comp-ref')).toHaveCount(10);
    await page.getByTitle('回路シミュレーション(SPICE)').click();
    await page.locator('.sim-primary').click();
    const result = page.locator('.sim-result');
    await expect(result).toContainText('AC(周波数特性)');
    await expect(result).toContainText('V(SENSE)');
    await page.getByRole('button', { name: 'PCB', exact: true }).click();
    await expect(page.locator('.pcb-part-body')).toHaveCount(10);
    await page.reload();
    await expect(heading).toBeVisible();
    await expect(page.locator('.pcb-part-body')).toHaveCount(10);
  } finally {
    await page.close();
  }
}

try {
  await startApi();
  if (process.argv.includes('--verify-cloud')) {
    await verifyProjectCompatibility(api, 'https://air-eda.bolitec.online');
  }
  process.env.AIR_EDA_DEV_API_BASE = api;
  let url = api;
  if (embedded) {
    for (const name of await readdir('dist-oss', { recursive: true })) {
      if (!path.extname(name)) continue;
      const response = await fetch(new URL(name.split(path.sep).join('/'), api));
      assert.equal(response.status, 200, name);
      if (name.endsWith('.wasm')) assert.equal(response.headers.get('content-type'), 'application/wasm');
      assert.deepEqual(Buffer.from(await response.arrayBuffer()), await readFile(path.join('dist-oss', name)), name);
    }
    assert.equal((await fetch(api + '/missing.js')).status, 404);
    assert.equal((await fetch(api + '/', { headers: { Origin: 'https://example.invalid' } })).status, 403);
  } else {
    ui = await preview({ mode: 'oss', preview: { host: '127.0.0.1', port: 0 } });
    url = `http://127.0.0.1:${ui.httpServer.address().port}`;
  }
  browser = await chromium.launch();
  let page = await browser.newPage();
  const hostedRequests = [];
  const observe = page => page.on('request', req => {
    if (/\/api\/v1\/(auth|teams|billing|workspace)(\/|\?|$)/.test(req.url())) hostedRequests.push(req.url());
  });
  observe(page);
  const name = 'ローカル検証基板';
  const message = 'シルクの基準線を保存';
  await page.goto(url);
  await page.getByRole('button', { name: '新規プロジェクト' }).click();
  await page.getByLabel('プロジェクト名').fill(name);
  await page.getByRole('button', { name: '新規作成' }).click();
  await expect(page.getByRole('heading', { name, exact: true })).toBeVisible();
  const id = new URL(page.url()).searchParams.get('project');
  const base = '/api/v1/projects/' + id;
  const list = await (await fetch(api + '/api/v1/projects?scope=mine')).json();
  assert.equal(list[0].visibility, 'private');
  assert.deepEqual(await (await fetch(api + '/api/v1/projects?scope=public')).json(), []);
  assert.equal((await fetch(api + '/api/v1/projects', {
    method: 'POST', headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ id: 'public-project', visibility: 'public' }),
  })).status, 400);
  const { board } = await (await fetch(api + base)).json();
  const mark = { id: 'local-mark', layer: 'silkscreen', width: 1.5, x1: 50, y1: 50, x2: 85, y2: 50 };
  await post(base + '/board', { ...board, traces: [mark] });
  await post(base + '/save');
  await page.getByRole('button', { name: '保存版を開く' }).click();
  await page.getByLabel('保存コメント').fill(message);
  await page.getByRole('button', { name: '保存版を作成' }).click();
  await expect(page.getByText('保存版を作成しました。')).toBeVisible();

  await page.close();
  await stopApi();
  await startApi();
  const loaded = await post(base + '/load');
  assert.equal(loaded.name, name);
  assert.deepEqual(loaded.board.traces, [mark]);
  page = await browser.newPage();
  observe(page);
  await page.goto(url);
  await page.getByRole('button', { name, exact: true }).click();
  await expect(page.getByRole('heading', { name, exact: true })).toBeVisible();
  await page.getByRole('button', { name: '保存版を開く' }).click();
  await page.reload();
  await expect(page.getByRole('listitem').getByText(message, { exact: true })).toBeVisible();
  assert.deepEqual(hostedRequests, []);
  for (const [route, method] of [['/api/v1/billing','GET'], ['/api/v1/billing/checkout','POST'],
    ['/api/v1/teams','GET'], ['/api/v1/auth/session','GET'], [base + '/access','PUT']]) {
    assert.equal((await fetch(api + route, { method })).status, 404, route);
  }
  assert.equal((await fetch(api + base, { headers: { Origin: 'https://example.invalid' } })).status, 403);
  const libraryPage = await browser.newPage();
  try { await checkLibraryManager(libraryPage, url, api); } finally { await libraryPage.close(); }
  if (rcSample) await checkRcSample(rcSample, url);
  if (airSample) await checkMetalDetector(airSample, /Air reference/i, url);
  if (ringSample) await checkMetalDetector(ringSample, /Cu ring 5 mm/i, url);
  console.log('OSS project creation, board save, restart, load, version history and edition isolation passed.');
} finally {
  await browser?.close();
  // Close Vite proxy connections before tearing down the API.
  if (ui) {
    ui.httpServer.closeAllConnections();
    await new Promise(resolve => ui.httpServer.close(resolve));
  }
  await stopApi();
  await rm(data, { recursive: true, force: true });
}
