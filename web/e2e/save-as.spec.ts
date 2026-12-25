import { readFileSync, rmSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test } from '@playwright/test';

const file = join(fileURLToPath(new URL('.', import.meta.url)), '.work', '新規', '売上の写し.hoppin.toml');

test('saves a new pipeline under a name, and never over another file', async ({ page }) => {
  rmSync(file, { force: true });
  await page.goto('/#pipeline');
  await page.evaluate(() => {
    localStorage.setItem('hoppin.locale', 'en');
    localStorage.removeItem('hoppin.pipeline');
  });
  await page.reload();
  await page.getByRole('button', { name: 'Clean a CSV file' }).click();
  await expect(page.locator('.status')).toHaveAttribute('data-state', 'ok');
  await page.keyboard.press('Control+s');
  const dialog = page.getByRole('dialog', { name: 'Save as' });
  await dialog.getByLabel('File name').fill('新規/売上の写し');
  await dialog.getByRole('button', { name: 'Save' }).click();
  await expect(dialog).toBeHidden();
  await expect(page.locator('.file-state')).toContainText('新規/売上の写し.hoppin.toml');
  expect(readFileSync(file, 'utf8')).toContain('[[steps]]');

  // A new one under the same name is refused and the file stays.
  const before = readFileSync(file, 'utf8');
  await page.getByRole('button', { name: 'New', exact: true }).click();
  await page.getByRole('menuitem', { name: /Monthly totals/ }).click();
  await expect(page.locator('.status')).toHaveAttribute('data-state', 'ok');
  await page.keyboard.press('Control+s');
  await dialog.getByLabel('File name').fill('新規/売上の写し');
  await dialog.getByRole('button', { name: 'Save' }).click();
  await expect(dialog.getByRole('alert')).toContainText('already');
  expect(readFileSync(file, 'utf8')).toBe(before);
});
