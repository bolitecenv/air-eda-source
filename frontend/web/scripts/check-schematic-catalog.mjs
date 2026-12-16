import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { expect } from '@playwright/test';

// Run with the fully installed library in an isolated test profile.
export async function checkSchematicCatalog(page) {
  const origin = new URL(page.url()).origin;
  const api = origin + '/api/v1';
  const tail = await (await fetch(api + '/components?offset=20000&limit=200')).json();
  const part = tail.components.find(row => row.name.includes(':') && row.pin_count > 0);
  assert.ok(part, 'Expected an imported symbol beyond the former 20,000-entry limit');
  const family = part.name.split(':')[0];
  const id = randomUUID();
  const created = await fetch(api + '/projects', {
    method: 'POST', headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ id, name: 'Schematic library test' }),
  });
  assert.ok(created.ok);
  await page.goto(origin + '/?project=' + id + '&view=schematic');
  await page.getByRole('button', { name: /^(Add parts|部品を追加)$/ }).click();
  const dialog = page.getByRole('dialog', { name: '部品を追加' });
  await expect(dialog.getByRole('button', { name: '全ライブラリ ' + tail.total, exact: true })).toBeVisible({ timeout: 60000 });
  await dialog.getByRole('navigation', { name: 'ライブラリ', exact: true }).getByText(family, { exact: true }).click();
  await dialog.getByLabel('選択中のライブラリ内を絞り込み').fill(part.name);
  const row = dialog.locator('.library-browser-row').filter({ has: page.getByText(part.name, { exact: true }) });
  await expect(row).toBeVisible();
  await row.click();
  await page.getByRole('img', { name: /^(Schematic canvas|回路図キャンバス)$/ }).click({ position: { x: 250, y: 160 } });
  await expect.poll(async () => {
    const project = await (await fetch(api + '/projects/' + id)).json();
    return project.schematic.components[0]?.symbol_ref;
  }).toBe(part.id);
  await page.reload();
  await expect(page.locator('.comp-ref')).toHaveCount(1);
  return { symbols: tail.total, family, placed: part.name };
}
