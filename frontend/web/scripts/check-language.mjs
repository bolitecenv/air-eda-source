// Run against a local OSS dev server. The failing import is mocked and never reaches storage.
import assert from 'node:assert/strict';
import { chromium } from '@playwright/test';

const url = new URL(process.argv[2] || 'http://127.0.0.1:5173/');
assert(['127.0.0.1', 'localhost'].includes(url.hostname));
const browser = await chromium.launch();
try {
  const context = await browser.newContext();
  const page = await context.newPage();
  const language = '.display-language-select select';
  async function select(tab, code) {
    await tab.locator('.home-settings-btn').click();
    await tab.locator(language).selectOption(code);
    await page.waitForSelector('html[lang=' + code + ']');
  }
  await page.goto(url.href);
  await select(page, 'en');
  await page.reload();
  await page.waitForSelector('html[lang=en]');
  await page.route('**/api/v1/projects/import**', route => route.fulfill({
    status: 422, json: { error: 'noncanonical or inconsistent project package (including library lock)' },
  }));
  await page.locator('input[accept=".zip"]').first().setInputFiles({
    name: 'fixture.zip', mimeType: 'application/zip', buffer: Buffer.from('test'),
  });
  await page.getByRole('alert').filter({hasText:'library lock'}).first().waitFor();
  const other = await context.newPage();
  await other.goto(url.href);
  await select(other, 'ja');
  await page.getByRole('alert').filter({hasText:'固定情報'}).first().waitFor();
  for (const [code, text] of [['zh-CN', '元件库锁定信息'], ['zh-TW', '元件庫鎖定資訊']]) {
    await other.locator(language).selectOption(code);
    await page.waitForSelector('html[lang="' + code + '"]');
    await page.getByRole('alert').filter({hasText:text}).first().waitFor();
  }
  await page.reload();
  await page.waitForSelector('html[lang="zh-TW"]');
  console.log('Language persistence, cross-tab changes and localized import errors passed.');
} finally {
  await browser.close();
}
