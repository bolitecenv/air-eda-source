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
