// Real browser, API and SQLite store. Run from frontend/web after build:oss.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtemp, rm } from 'node:fs/promises';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { chromium, expect } from '@playwright/test';
import { preview } from 'vite';

const binary = path.resolve(process.argv[2]);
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
  server = spawn(binary, [], {
    env: { PATH: process.env.PATH, AIR_EDA_API_PORT: String(port), AIR_EDA_DATA_DIR: data },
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

try {
  await startApi();
  process.env.AIR_EDA_DEV_API_BASE = api;
  ui = await preview({ mode: 'oss', preview: { host: '127.0.0.1', port: 0 } });
  const url = `http://127.0.0.1:${ui.httpServer.address().port}`;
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
  await page.getByRole('button', { name: 'バージョンを保存' }).click();
  await expect(page.getByText('バージョンを保存しました。')).toBeVisible();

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
  await expect(page.locator('.version-list strong').filter({ hasText: message })).toBeVisible();
  assert.deepEqual(hostedRequests, []);
  for (const [route, method] of [['/api/v1/billing','GET'], ['/api/v1/billing/checkout','POST'],
    ['/api/v1/teams','GET'], ['/api/v1/auth/session','GET'], [base + '/access','PUT']]) {
    assert.equal((await fetch(api + route, { method })).status, 404, route);
  }
  assert.equal((await fetch(api + base, { headers: { Origin: 'https://example.invalid' } })).status, 403);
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
