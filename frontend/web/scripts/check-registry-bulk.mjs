// Online test of a packaged app against the real air-eda-libraries release.
import assert from 'node:assert/strict';
import { mkdtemp, rm } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { _electron as electron, expect } from '@playwright/test';
import { checkSchematicCatalog } from './check-schematic-catalog.mjs';

const [executablePath] = process.argv.slice(2);
if (!executablePath) throw new Error('Pass the packaged AIR-eda executable');
const root = await mkdtemp(path.join(os.tmpdir(), 'air-eda-bulk-download-'));
let app;
async function openLibrary() {
  app = await electron.launch({
    executablePath, args: ['--user-data-dir=' + path.join(root, 'profile')],
    env: { ...process.env, AIR_EDA_API_PORT: '0', AIR_EDA_DATA_DIR: path.join(root, 'data') },
  });
  const page = await app.firstWindow();
  await page.waitForURL(/^http:\/\/127\.0\.0\.1:\d+\//);
  await page.getByRole('button', { name: '部品ライブラリー', exact: true }).click();
  return page;
}

async function read(page, endpoint) {
  const response = await fetch(new URL('/api/v1/' + endpoint, page.url()));
  assert.ok(response.ok, endpoint + ' returned ' + response.status);
  return response.json();
}
const bulk = page => page.getByRole('button', { name: /AIR EDAから一括ダウンロード/ });
try {
  let page = await openLibrary();
  const initial = await read(page, 'local-library/registry');
  const missing = Object.keys(initial.families).filter(id => !initial.families[id]);
  assert.ok(missing.length > 12);
  const starter = await read(page, 'components/device_r');
  const requests = [];
  await page.route('**/local-library/install-batch', async route => {
    requests.push(route.request().postDataJSON());
    if (requests.length === 2) {
      // A single injected connection failure. Every installed pack comes from the real release.
      await route.abort('internetdisconnected');
    } else {
      await route.continue();
    }
  });
  await bulk(page).click();
  await expect(page.getByRole('alert').filter({ hasText: '一括ダウンロードを中断' })).toBeVisible({ timeout: 180000 });
  const partial = await read(page, 'local-library/registry');
  assert.deepEqual(Object.keys(partial.families).filter(id => !initial.families[id] && partial.families[id]), requests[0]);
  await bulk(page).click();
  const complete = page.getByText('すべてのシンボル・フットプリント系列を取り込み済みです。');
  const failure = page.getByRole('alert').filter({ hasText: '一括ダウンロードを中断' });
  await expect(complete.or(failure)).toBeVisible({ timeout: 30 * 60 * 1000 });
  if (await failure.isVisible()) throw new Error(await failure.innerText());
  await expect(complete).toBeVisible();
  await expect(bulk(page)).toHaveCount(0);
  await expect(page.getByRole('progressbar', { name: '系列の取得状況' })).toHaveCount(0);
  assert.deepEqual(requests.slice(2).flat().sort(), missing.filter(id => !partial.families[id]).sort());
  assert.deepEqual(starter, await read(page, 'components/device_r'));
  await app.close();
  page = await openLibrary();
  await expect(page.getByText('すべてのシンボル・フットプリント系列を取り込み済みです。')).toBeVisible({ timeout: 60000 });
  await expect(bulk(page)).toHaveCount(0);
  const finished = await read(page, 'local-library/registry');
  assert.ok(Object.values(finished.families).every(Boolean));
  const catalog = await read(page, 'local-library/catalog');
  for (const family of ['Timer', 'Resistor_SMD']) assert.ok(catalog.some(row => row.family === family));
  const schematic = await checkSchematicCatalog(page);
  console.log(JSON.stringify({
    schematic,
    families: Object.keys(finished.families).length, downloaded: missing.length,
    symbols: catalog.filter(row => row.kind === 'symbol').length,
    footprints: catalog.filter(row => row.kind === 'footprint').length,
  }));
} finally {
  if (app) await app.close().catch(() => {});
  await rm(root, { recursive: true, force: true });
}
