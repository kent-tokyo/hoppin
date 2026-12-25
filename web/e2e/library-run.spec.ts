import { writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test } from '@playwright/test';

const work = join(dirname(fileURLToPath(import.meta.url)), '.work');

test('runs a file from the library and offers what it wrote', async ({ page }) => {
  writeFileSync(
    join(work, 'quick-run.toml'),
    'name = "quick job"\n[[steps]]\nname = "in"\ntype = "csv-input"\nfile = "売上.csv"\n[[steps]]\nname = "out"\ntype = "csv-output"\nfile = "quick-out.csv"\n',
  );
  await page.goto('/#/library');
  await page.evaluate(() => localStorage.setItem('hoppin.locale', 'en'));
  await page.reload();
  await page.getByRole('button', { name: 'Run: quick job' }).click();
  await expect(page.getByText('out → quick-out.csv')).toBeVisible();
  await page.locator('.run form').getByRole('button', { name: 'Run', exact: true }).click();
  await expect(page.locator('.run .result')).toContainText('4 rows');
  await expect(page).toHaveTitle(/quick job · Hoppin$/);
  await page.getByRole('button', { name: 'View', exact: true }).click();
  await expect(page.locator('.run table')).toContainText('りんご');
  const download = page.waitForEvent('download');
  await page.getByRole('link', { name: 'Download' }).click();
  expect((await download).suggestedFilename()).toBe('quick-out.csv');
  await expect(page).toHaveURL(/#\/library$/);
});
