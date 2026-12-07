// Run against an isolated local edition. This opt-in check contacts the pinned KiCad GitLab repository.
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { chromium, expect } from '@playwright/test';

const origin = new URL(process.argv[2]).origin;
const sample = await readFile(new URL('../../../docs/samples/rc-low-pass.air-eda.zip', import.meta.url));
const imported = await fetch(origin + '/api/v1/projects/import', { method: 'POST', body: sample });
assert.equal(imported.status, 201);
const { id } = await imported.json();
const browser = await chromium.launch({args: ['--use-angle=swiftshader','--enable-unsafe-swiftshader']});
try {
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  const downloads = [];
  page.on('request', req => { if (new URL(req.url()).hostname === 'gitlab.com') downloads.push(req.url()); });
  page.on('pageerror', error => console.error(error));
  const view = async project => {
    await page.goto(origin + '/?project=' + encodeURIComponent(project));
    await page.getByRole('button', { name: 'PCB', exact: true }).click();
    await page.getByTitle('3D', {exact:true}).first().click();
  };
  await view(id);
  const prompt = page.locator('.pcb-model-download');
  await expect(prompt).toContainText('3 種類');
  await prompt.getByText('今回はスキップ').click();
  assert.equal(downloads.length, 0);
  await prompt.getByText('3Dモデルの取得設定').click();
  const host = 'https://gitlab.com/api/v4/projects/21604637/**';
  await page.route(host, route => route.fulfill({body:'invalid STEP', contentType:'application/octet-stream'}));
  await prompt.getByText('この基板のモデルを取得').click();
  await expect(prompt.getByRole('alert')).toContainText('一致しません');
  await expect(prompt).toContainText('3 種類');
  await page.unroute(host);
  downloads.length = 0;
  await prompt.getByText('この基板のモデルを取得').click();
  const status = page.locator('.pcb-3d-status');
  await expect(status).toContainText('6 / 6 件を表示', { timeout: 120000 });
  assert.equal(downloads.length, 3);
  assert.equal(new Set(downloads).size, 3);
  const archive = await fetch(origin + '/api/v1/projects/' + id + '/download');
  assert.equal(archive.status, 200);
  const reopened = await fetch(origin + '/api/v1/projects/import', {method:'POST', body:await archive.arrayBuffer()});
  assert.equal(reopened.status, 201);
  downloads.length = 0;
  await page.route(host, route => route.abort());
  await view((await reopened.json()).id);
  await expect(status).toContainText('6 / 6 件を表示', { timeout:30000 });
  assert.equal(downloads.length,0);
  console.log('Verified consent, rejection of corrupt data, three official STEP downloads for six placements and offline reuse after ZIP transfer.');
} finally {
  await browser.close();
}
