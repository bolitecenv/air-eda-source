import assert from 'node:assert/strict';
import { expect } from '@playwright/test';

export async function checkSchematicTools(page) {
  const rail = page.getByRole('navigation', { name: /^(回路図ツール|Schematic tools)$/ });
  for (const locale of [
    { lang: 'en', settings: /^設定$/, close: 'Close', wire: 'Wire tool', parts: 'Add parts',
      captions: ['Select', 'Move', 'Delete', 'Parts', 'Wire', 'Label', 'No conn.', 'Module', 'Port', 'Box', 'Text'] },
    { lang: 'ja', settings: /^Settings$/, close: '閉じる', wire: '配線ツール', parts: '部品を追加',
      captions: ['選択', '移動', '削除', '部品追加', '配線', 'ラベル', '未接続', 'モジュール', 'ポート', '矩形', '文字'] },
  ]) {
    await page.getByRole('button', { name: locale.settings }).click();
    const settings = page.getByRole('dialog', { name: /^(設定|Settings)$/ });
    await settings.getByRole('combobox', { name: /表示言語|Display language/ }).selectOption(locale.lang);
    await settings.getByRole('button', { name: locale.close }).click();
    await expect(page.locator('html')).toHaveAttribute('lang', locale.lang);
    await expect(rail.locator('.tool-rail-caption')).toHaveText(locale.captions);
    for (const button of await rail.getByRole('button').all()) {
      await button.scrollIntoViewIfNeeded();
      const fits = await button.evaluate(element => {
        const bounds = element.getBoundingClientRect();
        const icon = element.querySelector('svg').getBoundingClientRect();
        const caption = element.querySelector('.tool-rail-caption').getBoundingClientRect();
        return caption.top >= icon.bottom && caption.bottom <= bounds.bottom
          && caption.left >= bounds.left && caption.right <= bounds.right;
      });
      assert.ok(fits, await button.innerText());
    }
    const wire = rail.getByRole('button', { name: locale.wire, exact: true });
    await wire.click();
    await expect(wire).toHaveAttribute('aria-pressed', 'true');
    await rail.getByRole('button', { name: locale.parts, exact: true }).click();
    const parts = page.getByRole('dialog', { name: locale.parts, exact: true });
    await expect(parts).toBeVisible();
    await parts.getByRole('button', { name: locale.close }).click();
  }
  await rail.getByRole('button', { name: '選択ツール' }).click();
}
