import { test, expect } from '@playwright/test';
import { writeFileSync } from 'node:fs';
import { resolve } from 'node:path';

test('reviews selected files and clears a stale plan after edits', async ({ page }) => {
  const folder = resolve('e2e/.work');
  writeFileSync(resolve(folder, 'sales_202611.csv'), 'YM,amount\n202611,10\n');
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto('/#/replace');
  await expect(page.getByRole('heading', { name: 'Replace monthly data' })).toBeVisible();
  await page.getByLabel('Folder', { exact: true }).fill(folder);
  await page.getByLabel('File name pattern').fill('sales_*.csv');
  await page.getByRole('button', { name: 'Find files' }).click();
  await expect(page.getByText('sales_202611.csv')).toBeVisible();
  await page.getByLabel('Table', { exact: true }).fill('DB.S.T');
  await page.getByPlaceholder('年月').fill('YM');
  await page.getByLabel('Period', { exact: true }).fill('202610,202611');
  await page.getByRole('button', { name: 'Review', exact: true }).click();
  await expect(page.getByRole('heading', { name: 'What runs' })).toBeVisible();
  await expect(page.getByText('1 months replaced, 1 unchanged, 0 deleted')).toBeVisible();
  await page.getByLabel('Table', { exact: true }).fill('DB.S.OTHER');
  await expect(page.getByRole('heading', { name: 'What runs' })).toHaveCount(0);
});
