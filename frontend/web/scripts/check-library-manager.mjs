// Exercise the pre-existing catalog and compare-and-set import over the local API.
import assert from 'node:assert/strict';
import { expect } from '@playwright/test';

export async function checkLibraryManager(page, url, api) {
  await page.goto(url);
  await page.getByRole('button', { name: '部品ライブラリー', exact: true }).click();
  await page.getByRole('button', { name: /^基本部品/ }).click();
  await page.getByRole('searchbox', { name: '部品を検索' }).fill('device_r');
  await expect(page.getByLabel('部品の詳細')).toContainText('Device:R');
  await expect(page.getByLabel('シンボル形状')).toBeVisible();
  await expect(page.getByLabel('フットプリント形状')).toBeVisible();
  // Both leads of the bundled connector enter the left edge at their own Y.
  // Aiming them at the body centre instead makes them converge diagonally.
  await page.getByRole('searchbox', { name: '部品を検索' }).fill('connector_generic_conn_01x02');
  await expect(page.getByLabel('部品の詳細')).toContainText('Connector_Generic:Conn_01x02');
  const leads = page.getByLabel('シンボル形状').locator('line');
  await expect(leads).toHaveCount(2);
  const endpoints = await leads.evaluateAll(lines => lines.map(line =>
    ['x1', 'y1', 'x2', 'y2'].map(attr => Number(line.getAttribute(attr))),
  ));
  assert.deepEqual(endpoints, [[-5.08, 0, -1.27, 0], [-5.08, -2.54, -1.27, -2.54]]);
  const kinds = page.getByRole('group', { name: 'ライブラリーの種類' });
  await kinds.getByRole('button', { name: 'フットプリント', exact: true }).click();
  await page.getByRole('searchbox', { name: '部品を検索' }).fill('Resistor_SMD');
  await expect(page.getByLabel('フットプリント形状')).toBeVisible();
  await expect(page.getByLabel('シンボル形状')).toHaveCount(0);
  await kinds.getByRole('button', { name: '3Dモデル' }).click();
  await page.getByRole('searchbox', { name: '3Dモデルを検索' }).fill('R_0603_1608Metric');
  await expect(page.getByLabel('3Dモデルの詳細')).toContainText('R_0603_1608Metric.step');
  await expect(page.getByLabel('3Dモデルの詳細')).toContainText('Resistor_SMD:R_0603_1608Metric');
  await page.getByRole('button', { name: 'ライブラリーを追加' }).click();
  await expect(page.locator('#kicad-family')).toBeVisible();

  const registry = await (await fetch(api + '/api/v1/local-library/registry')).json();
  assert.equal(registry.families.starter, true);
  assert.equal(registry.families.Device, true);
  assert.equal(registry.families.Timer, false);
  await expect(page.locator('#local-libraries-heading')).toHaveText('air-eda-libraries ' + registry.version);
  const installed = await (await fetch(api + '/api/v1/local-library/catalog')).json();
  assert.ok(installed.some(row => row.family === 'Device' && row.origin === 'air-eda-libraries'));

  const endpoint = api + '/api/v1/local-library/transfer';
  const item = async (kind, id, path) => ({ kind, id, record: await (await fetch(api + path)).json() });
  const resistor = await item('symbol', 'device_r', '/api/v1/components/device_r');
  const fpId = resistor.record.footprint.name;
  const fp = await item('footprint', fpId, '/api/v1/footprints/geometry?ref=' + encodeURIComponent(fpId));
  const transfer = (items, expected) =>
    fetch(endpoint, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ source: 'project', items, expected }),
    });
  const same = await (await transfer([resistor, fp])).json();
  assert.deepEqual(
    same.items.map((i) => i.status),
    ['same', 'same'],
  );
  const a = {
    kind: 'symbol',
    id: 'manager_test',
    record: { ...resistor.record, id: 'manager_test', name: 'Test:Original' },
  };
  const preview = await (await transfer([a])).json();
  assert.equal(preview.items[0].status, 'new');
  assert.equal((await transfer([a], preview.revision)).status, 200);
  const b = { ...a, record: { ...a.record, name: 'Test:Updated' } };
  const next = await (await transfer([b])).json();
  assert.deepEqual(next.items[0].fields, ['name']);
  const c = { ...a, record: { ...a.record, name: 'Test:Concurrent' } };
  const other = await (await transfer([c])).json();
  assert.equal((await transfer([c], other.revision)).status, 200);
  assert.equal((await transfer([b], next.revision)).status, 409);
  assert.equal((await (await fetch(api + '/api/v1/components/manager_test')).json()).name, 'Test:Concurrent');
  const bad = { ...b, record: { ...b.record, footprint: { name: 'Missing:Pad' } } };
  assert.equal((await transfer([bad])).status, 422);
}
