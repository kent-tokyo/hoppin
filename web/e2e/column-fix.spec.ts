import { expect, test } from '@playwright/test';

const pipeline = {
  kind: 'pipeline',
  name: '列名の間違い',
  description: null,
  parameters: [],
  steps: [
    { name: '売上', type: 'csv-input', fields: [{ key: 'file', value: '"売上.csv"' }] },
    { name: '東京', type: 'filter', fields: [{ key: 'condition', value: `"店名 = '東京'"` }] },
    { name: '出力', type: 'csv-output', fields: [{ key: 'file', value: '"絞り込み.csv"' }] },
  ],
  hops: [
    { from: '売上', to: '東京', when: 'rows' },
    { from: '東京', to: '出力', when: 'rows' },
  ],
  layout: { 売上: [40, 40], 東京: [280, 40], 出力: [520, 40] },
};

test('offers the meant column for a wrong one, and puts picked columns into a setting', async ({ page }) => {
  await page.goto('/#pipeline');
  await page.evaluate((p) => {
    localStorage.setItem('hoppin.locale', 'en');
    localStorage.setItem('hoppin.pipeline', JSON.stringify(p));
  }, pipeline);
  await page.reload();
  await page.locator('.node[data-name="東京"]').click();
  await page.locator('.preview-btn').click();
  await page.getByRole('button', { name: 'Change to "店舗"' }).click();
  const condition = page.locator('.inspector label.field', { hasText: 'condition' }).locator('input');
  await expect(condition).toHaveValue("店舗 = '東京'");

  await page.getByRole('button', { name: 'Read the column names' }).click();
  await condition.fill("= '東京'");
  await condition.press('Home');
  await page.locator('.column-pick').getByRole('button', { name: '店舗' }).click();
  await expect(condition).toHaveValue("店舗= '東京'");
});
