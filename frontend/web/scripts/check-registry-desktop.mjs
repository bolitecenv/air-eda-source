// Online smoke test for a packaged desktop app against the public library release.
import assert from 'node:assert/strict';
import { mkdtemp, rm } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { _electron as electron, expect } from '@playwright/test';

const [executablePath, screenshot] = process.argv.slice(2);
if (!executablePath) throw new Error('Pass the packaged AIR-eda executable');
const root = await mkdtemp(path.join(os.tmpdir(), 'air-eda-registry-test-'));
let app;
async function launch() {
  app = await electron.launch({ executablePath, args: ['--user-data-dir=' + path.join(root, 'profile')],
    env: { ...process.env, AIR_EDA_API_PORT: '0', AIR_EDA_DATA_DIR: path.join(root, 'data') } });
  const page = await app.firstWindow();
  await page.waitForURL(/^http:\/\/127\.0\.0\.1:\d+\//);
  // Exercise the official download on machines that already have KiCad installed.
  await app.evaluate(({ ipcMain }) => {
    ipcMain.removeHandler('air-local-kicad-model');
    ipcMain.handle('air-local-kicad-model', () => null);
  });
  await page.getByRole('button', { name: '部品ライブラリー', exact: true }).click();
  return page;
}
try {
  let page = await launch();
  const api = () => new URL('/api/v1/', page.url()).href;
  const registry = () => fetch(api() + 'local-library/registry').then(r => r.json());
  const initial = await registry();
  assert.equal(initial.families.starter, true);
  assert.equal(initial.families.Device, true);
  assert.equal(initial.families.Timer, false);
  await page.getByRole('button', { name: 'ライブラリーを追加', exact: true }).click();
  const refreshed = page.waitForResponse(r => r.url().endsWith('/local-library/registry') && r.request().method() === 'POST');
  await page.getByRole('button', { name:'配布カタログを更新' }).click();
  assert.equal((await refreshed).status(),200);
  async function install(family) {
    await page.locator('#kicad-family').selectOption(family);
    const completed = page.waitForResponse(r => r.url().endsWith('/local-library/' + family), {timeout:90000});
    await page.getByRole('button', { name:'ダウンロードして追加' }).click();
    const response = await completed;
    assert.equal(response.status(),200,await response.text());
  }
  await install('Timer');
  await expect(page.locator('.lm-list > small')).toHaveText('67 件');
  await expect(page.getByLabel('部品の詳細')).toContainText('air-eda-libraries');
  await expect(page.getByLabel('フットプリント形状')).toBeVisible();
  await page.getByRole('button', { name: 'ライブラリーを追加', exact: true }).click();
  await install('footprints-Resistor_SMD');
  await expect(page.locator('.lm-list-head')).toContainText('Resistor_SMD');
  await expect(page.getByLabel('フットプリント形状')).toBeVisible();
  await page.getByRole('group', {name:'ライブラリーの種類'}).getByRole('button',{name:'3Dモデル'}).click();
  await page.getByRole('searchbox', {name:'3Dモデルを検索'}).fill('R_0603_1608Metric.step');
  const detail = page.getByLabel('3Dモデルの詳細');
  await expect(detail).toContainText('公式モデルあり · 未取得');
  const upstream = page.waitForResponse(r => r.url().startsWith('https://gitlab.com/api/v4/projects/21604637/repository/files/'), {timeout:90000});
  await detail.getByRole('button',{name:'公式STEPを取得して表示'}).click();
  const step = await upstream;
  assert.equal(step.status(),200);
  await expect(detail.locator('canvas')).toBeVisible({timeout:40000});
  if (screenshot) await page.screenshot({ path: screenshot });
  await app.close();
  page = await launch();
  const after = await registry();
  for (const family of ['starter','Device','Timer','footprints-Resistor_SMD']) assert.equal(after.families[family],true);
  console.log('Fresh desktop imported default packs; live catalog, Timer and Resistor_SMD installed; official STEP fetched and rendered; restart retained both families.');
} finally {
  if (app) await app.close().catch(() => {});
  await rm(root,{recursive:true,force:true});
}
