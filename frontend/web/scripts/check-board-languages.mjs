// Run against a local project copy with a schematic and PCB. No edits or mocked reports.
import { chromium, expect } from '@playwright/test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { createHash } from 'node:crypto';

const url = new URL(process.argv[2]);
const project = url.searchParams.get('project');
assert(project && ['localhost', '127.0.0.1'].includes(url.hostname));
const home = url.origin;
const endpoint = home + '/api/v1/projects/' + encodeURIComponent(project);
const load = (code) =>
  JSON.parse(readFileSync(new URL('../src/locales/' + code + '.json', import.meta.url), 'utf8'));
const codes = Object.keys(load('languages'));
const fingerprint = (data) => createHash('sha256').update(JSON.stringify(data)).digest('hex');
async function snapshot() {
  const result = await fetch(endpoint);
  assert(result.ok);
  const { board, schematic, design_rules } = await result.json();
  assert(board && schematic);
  return fingerprint({ board, schematic, design_rules });
}
const before = await snapshot();
const browser = await chromium.launch();
try {
  const ctx = await browser.newContext({ viewport: { width: 1480, height: 960 } });
  const page = await ctx.newPage();
  const settings = await ctx.newPage();
  const errors = [];
  for (const tab of [page, settings]) tab.on('pageerror', (err) => errors.push(err.message));
  await settings.goto(home);
  await settings.locator('.home-settings-btn').click();
  async function select(code) {
    await settings.locator('.display-language-select select').selectOption(code);
    await expect(page.locator('html')).toHaveAttribute('lang', code);
  }
  for (const view of ['schematic', 'pcb']) {
    url.searchParams.set('view', view);
    await page.goto(url.href);
    const pcb = view === 'pcb';
    const canvas = page.locator(pcb ? '.pcb-editor-canvas' : '.module-instance-symbol').first();
    await canvas.waitFor({ timeout: 45000 });
    await select('ja');
    const checks = [];
    const onCheck = (req) => {
      if (req.url().endsWith((pcb ? '/board' : '/schematic') + '/design-check')) checks.push(req.url());
    };
    page.on('request', onCheck);
    const response = page.waitForResponse(
      (r) => r.url().endsWith((pcb ? '/board' : '/schematic') + '/design-check'),
      { timeout: 120000 },
    );
    if (pcb) await page.getByRole('button', { name: /DRC/ }).first().click();
    else await page.getByTitle(load('ja')['ui.electrical_rules_check_erc'], { exact: true }).first().click();
    const result = await response;
    assert(result.ok());
    const { report } = await result.json();
    const panel = page.locator('.pcb-drc-popover').first();
    for (const code of codes) {
      await select(code);
      const dict = load(code);
      await expect(panel.locator('.pcb-drc-title')).toHaveText(dict[pcb ? 'ui.drcTitle' : 'labels.designCheck']);
      await expect(panel.getByRole('button', { name: dict['ui.rerun'], exact: true })).toBeVisible();
      await expect(canvas).toBeVisible();
      const text = await panel.innerText();
      assert(!/\{\d+\}|\bundefined\b/.test(text), code + ' unresolved field');
      if (process.argv[3]) await page.screenshot({ path: join(process.argv[3], view + '-' + code + '.png') });
      console.log(view, code, report.issues.length, 'issues', text.slice(0, 45).replaceAll('\n', ' '));
    }
    page.off('request', onCheck);
    assert.equal(checks.length, 1, 'Changing language must not restart a design check');
  }
  const panel = page.locator('.pcb-drc-popover').first();
  for (const mode of ['dfm', 'pcba']) {
    const isDfm = mode === 'dfm';
    const received = page.waitForResponse(
      (r) => r.url().includes(isDfm ? '/board/dfm-comparison' : '/pcba-check?'),
      { timeout: 120000 },
    );
    await panel.getByRole('tab', { name: isDfm ? /JLCPCB DFM/ : /PCBA/ }).click();
    const result = await received;
    assert(result.ok(), mode + ' HTTP ' + result.status());
    const data = await result.json();
    const status = panel.locator(isDfm ? '.pcb-dfm-kpi-strip' : '.pcb-pcba-status');
    await status.waitFor({ timeout: 30000 });
    for (const code of codes) {
      await select(code);
      const dict = load(code);
      await expect(panel.locator('.pcb-drc-title')).toHaveText(dict[isDfm ? 'ui.dfmTitle' : 'ui.pcba_check']);
      await expect(status).toBeVisible();
      if (isDfm) await expect(status).toContainText(dict['labels.danger']);
      console.log(
        mode,
        code,
        isDfm ? data.categories.length : data.issues.length,
        (await status.innerText()).replaceAll('\n', ' ').slice(0, 120),
      );
      if (process.argv[3]) await page.screenshot({ path: join(process.argv[3], mode + '-' + code + '.png') });
    }
  }
  assert.deepEqual(errors, []);
  assert.equal(await snapshot(), before);
  console.log('Design unchanged:', before);
} finally {
  await browser.close();
}
