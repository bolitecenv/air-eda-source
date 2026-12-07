// Exercise the installed application, its bundled server and the shared project database.
import assert from 'node:assert/strict';
import { mkdtemp, rm } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { _electron as electron, expect } from '@playwright/test';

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

try {
  let page = await launch();
  const dashboard = page.getByRole('main');
  await expect(dashboard.getByRole('heading', { name: 'ローカルプロジェクト' })).toBeVisible();
  // The dashboard must paint its light surface over the dark editor shell.
  await expect(dashboard).toHaveCSS('background-color', 'rgb(245, 246, 248)');
  await expect(dashboard).toHaveCSS('color', 'rgb(38, 51, 69)');
  const catalog = await (await fetch(address + '/api/v1/components')).json();
  assert.deepEqual(catalog.components.map(part => part.id).sort(),
    ['connector_generic_conn_01x02', 'device_c', 'device_led', 'device_r']);
  for (const part of catalog.components) {
    const geometry = await (await fetch(address + '/api/v1/footprints/geometry?ref=' +
      encodeURIComponent(part.footprint))).json();
    assert.deepEqual(geometry.pads.map(pad => pad.pin).sort(), ['1', '2']);
    assert.equal(part.pin_count, 2);
  }
  // The selection filter and the tool palette must both work in a short window.
  await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].setContentSize(1000, 650));
  await page.getByLabel('プロジェクト名').fill('Starter library test');
  await page.getByRole('button', { name: '新規作成' }).click();
  await page.getByRole('button', { name: 'Schematic', exact: true }).click();
  await page.getByRole('button', { name: /^(Add parts|部品を追加)$/ }).click();
  await page.locator('#library-global-search').fill('Device:R');
  await page.locator('.library-browser-row').filter({ hasText: 'Device:R' }).first().click();
  await page.getByRole('img', { name: 'Schematic canvas' }).click({ position: { x: 250, y: 160 } });
  await expect(page.locator('.comp-ref')).toHaveText('R1');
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
  await page.goto(address);
  await page.getByLabel('プロジェクトZIPを開く').setInputFiles(sample);
  const name = 'RC ローパスフィルタ';
  await expect(page.getByRole('heading', { name, exact: true })).toBeVisible();
  await page.getByRole('button', { name: 'Schematic', exact: true }).click();
  await expect(page.locator('.comp-ref')).toHaveCount(6);
  await stop();
  page = await launch();
  await page.getByRole('button', { name, exact: true }).click();
  await page.getByRole('button', { name: 'PCB', exact: true }).click();
  await expect(page.locator('.pcb-part-body')).toHaveCount(6);
  await stop();
  console.log('Installed desktop application reopened the saved RC project after a full restart.');
} finally {
  if (app) await app.close();
  await rm(temp, { recursive: true, force: true });
}
