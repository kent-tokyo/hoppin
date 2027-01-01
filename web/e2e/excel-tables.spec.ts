import { expect, test } from '@playwright/test';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

test('one of two tables on an Excel sheet can be chosen', async ({ page }, testInfo) => {
  await page.goto('/#inspect');
  await page.evaluate(() => localStorage.setItem('hoppin.locale', 'ja'));
  await page.reload();
  await page.locator('input[type=file]').setInputFiles({
    name: 'two_tables.xlsx',
    mimeType: 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet',
    buffer: readFileSync(resolve('../fixtures/excel/two_tables.xlsx')),
  });
  const tables = page.getByRole('region', { name: 'このシートの表' });
  await expect(tables.getByRole('button')).toHaveCount(2);
  const second = tables.getByRole('button', { name: /E3:F5/ });
  await second.click();
  await expect(second).toHaveAttribute('aria-pressed', 'true');
  await expect(page.locator('#xl-range')).toHaveValue('E3:F5');
  // The list stays, so the other table can be chosen next.
  await expect(tables.getByRole('button')).toHaveCount(2);
  await page.screenshot({ path: testInfo.outputPath('tables.png'), fullPage: true, animations: 'disabled' });
});
