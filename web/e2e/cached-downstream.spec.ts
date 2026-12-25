import { expect, test } from '@playwright/test';
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

test('previews and refreshes a later step from cached input without writing outputs', async ({ page }) => {
  const file = join(import.meta.dirname, '.work', '売上.csv');
  const original = readFileSync(file, 'utf8');
  const p = { kind: 'pipeline', name: 'cache', description: null, parameters: [],
    steps: [
      { name: '売上', type: 'csv-input', fields: [{ key: 'file', value: '"売上.csv"' }] },
      { name: '東京', type: 'filter', fields: [{ key: 'condition', value: '"店舗 = \'東京\'"' }] },
      { name: '出力', type: 'csv-output', fields: [{ key: 'file', value: '"cached-downstream.csv"' }] },
    ], hops: [{ from: '売上', to: '東京', when: 'rows' }, { from: '東京', to: '出力', when: 'rows' }], layout: {},
  };
  try {
    await page.goto('/#pipeline');
    await page.evaluate((pipeline) => { localStorage.setItem('hoppin.locale', 'en'); localStorage.setItem('hoppin.pipeline', JSON.stringify(pipeline)); }, p);
    await page.reload();
    await expect(page.locator('.status')).toHaveAttribute('data-state', 'ok');
    await page.locator('.node[data-name="東京"]').click();
    const cache = page.locator('section[aria-label="Cached input rows"]');
    await page.locator('.inspect-tools > summary').click();
    await cache.getByRole('button', { name: 'Cache input rows' }).click();
    await expect(cache).toContainText('売上: 4');
    writeFileSync(file, '店舗,商品,金額\n東京,変更後,99\n');
    await cache.getByLabel('Preview through step').selectOption('出力');
    await cache.getByRole('button', { name: 'Preview cached rows' }).click();
    const preview = page.locator('section.preview', { hasText: 'Rows from 出力' });
    await expect(preview).toContainText('Using cached rows');
    await expect(preview).toContainText('りんご');
    await expect(preview).not.toContainText('変更後');
    await preview.getByRole('button', { name: 'Preview again' }).click();
    await expect(preview).toContainText('りんご');
    await expect(preview).not.toContainText('変更後');
    expect(existsSync(join(import.meta.dirname, '.work', 'cached-downstream.csv'))).toBe(false);
  } finally { writeFileSync(file, original); }
});
