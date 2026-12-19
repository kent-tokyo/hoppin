import { expect, test, type Page } from '@playwright/test';
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const WORK = join(import.meta.dirname, '.work');
const field = (key: string, value: string) => ({ key, value });
const FILTER = {
  kind: 'pipeline', name: '東京の売上', description: null, parameters: [],
  steps: [
    { name: '売上', type: 'csv-input', fields: [field('file', '"売上.csv"')] },
    { name: '東京', type: 'filter', fields: [field('condition', '"店舗 = \'東京\'"')] },
    { name: '出力', type: 'csv-output', fields: [field('file', '"東京.csv"')] },
  ],
  hops: [{ from: '売上', to: '東京', when: 'rows' }, { from: '東京', to: '出力', when: 'rows' }],
  layout: { 売上: [40, 40], 東京: [280, 40], 出力: [520, 40] },
};
async function openWith(page: Page, pipeline: object) {
  await page.goto('/#pipeline');
  await page.evaluate((p) => {
    localStorage.setItem('hoppin.locale', 'en');
    localStorage.setItem('hoppin.pipeline', JSON.stringify(p));
  }, pipeline);
  await page.reload();
  await expect(page.locator('.editor .toolbar')).toBeVisible();
  await expect(page.locator('.status')).toHaveAttribute('data-state', 'ok');
}

test('replays cached input rows and rejects changed upstream steps', async ({ page }) => {
  const file = join(WORK, '売上.csv');
  const original = readFileSync(file, 'utf8');
  try {
    const pipeline = structuredClone(FILTER);
    pipeline.steps[2].fields = [field('file', '"キャッシュ未出力.csv"')];
    await openWith(page, pipeline);
    await page.locator('.node[data-name="東京"]').click();
    const box = page.locator('section[aria-label="Cached input rows"]');
    await box.getByRole('button', { name: 'Cache input rows' }).click();
    await expect(box).toContainText('売上: 4');
    writeFileSync(file, '店舗,商品,金額\n名古屋,新規,99\n');
    const condition = page.locator('.inspector label.field', { hasText: 'condition' }).locator('input, textarea').first();
    await condition.fill("店舗 = '大阪'");
    await condition.press('Tab');
    await box.getByRole('button', { name: 'Preview cached rows' }).click();
    const preview = page.locator('section.preview', { hasText: 'Rows from 東京' });
    await expect(preview).toContainText('みかん');
    await expect(preview).not.toContainText('新規');
    expect(existsSync(join(WORK, 'キャッシュ未出力.csv'))).toBe(false);
    // The selected step can change, but an upstream definition change cannot.
    await page.locator('.node[data-name="売上"]').click();
    const source = page.locator('.inspector label.field', { hasText: 'file' }).locator('input').first();
    await source.fill('other.csv');
    await source.press('Tab');
    await page.locator('.node[data-name="東京"]').click();
    await box.getByRole('button', { name: 'Preview cached rows' }).click();
    await expect(page.locator('.banner.bad')).toContainText('upstream pipeline');
    await box.getByRole('button', { name: 'Clear cache' }).click();
    await expect(box.getByRole('button', { name: 'Preview cached rows' })).toHaveCount(0);
  } finally {
    writeFileSync(file, original);
  }
});

test('pauses on matching cached rows, continues and cancels', async ({ page }) => {
  const pipeline = structuredClone(FILTER);
  pipeline.steps[2].fields = [field('file', '"breakpoint-unused.csv"')];
  await openWith(page, pipeline);
  await page.locator('.node[data-name="東京"]').click();
  const box = page.locator('section[aria-label="Cached input rows"]');
  await box.getByRole('button', { name: 'Cache input rows' }).click();
  await expect(box).toContainText('売上: 4');
  await box.getByLabel('Break when').fill("店舗 = '東京'");
  await box.getByRole('button', { name: 'Start debugging' }).click();
  await expect(box).toContainText('Paused at match 1');
  await expect(box.locator('.debug-row')).toContainText('りんご');
  await expect(page.locator('.inspector label.field', { hasText: 'condition' }).locator('input, textarea').first()).toBeDisabled();
  await box.getByRole('button', { name: 'Continue', exact: true }).click();
  await expect(box).toContainText('Paused at match 2');
  await expect(box.locator('.debug-row')).toContainText('ぶどう');
  await page.locator('.node[data-name="売上"]').click();
  await expect(page.getByRole('button', { name: 'Cancel debugging' })).toBeVisible();
  await page.getByRole('button', { name: 'Show step' }).click();
  await box.getByRole('button', { name: 'Cancel debugging' }).click();
  await expect(box.getByRole('button', { name: 'Start debugging' })).toBeVisible();
  await expect(page.locator('.inspector label.field', { hasText: 'condition' }).locator('input, textarea').first()).toBeEnabled();
  expect(existsSync(join(WORK, 'breakpoint-unused.csv'))).toBe(false);
});
