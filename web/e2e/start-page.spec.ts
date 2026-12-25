import { writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test } from '@playwright/test';

const work = join(dirname(fileURLToPath(import.meta.url)), '.work');

test('starts on the library when there are files, with the rare pages under More', async ({ page }) => {
  writeFileSync(join(work, 'start-page.toml'), 'name = "start page"\n[[steps]]\nname = "in"\ntype = "csv-input"\nfile = "売上.csv"\n');
  await page.goto('/');
  await page.evaluate(() => localStorage.setItem('hoppin.locale', 'en'));
  await page.reload();
  await expect(page.getByRole('heading', { name: 'Pipelines and workflows' })).toBeVisible();
  // A page named in the address is that page.
  await page.goto('/#inspect');
  await expect(page.locator('input[type=file]')).toHaveCount(1);
  await expect(page.getByRole('link', { name: 'Recovery' })).toBeHidden();
  await page.locator('.more summary').click();
  await page.getByRole('link', { name: 'Recovery' }).click();
  await expect(page.locator('.more summary')).toContainText('Recovery');
  await expect(page.getByRole('link', { name: 'Recovery' })).toBeHidden();
});
