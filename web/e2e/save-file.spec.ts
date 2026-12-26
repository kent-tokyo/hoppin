import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test } from '@playwright/test';

const file = join(fileURLToPath(new URL('.', import.meta.url)), '.work', '上書き.toml');
const definition = `name = "上書き"
[[steps]]
name = "read"
type = "csv-input"
file = "売上.csv"
`;

test('saves the opened file back, and asks before unsaved work is replaced', async ({ page }) => {
  writeFileSync(file, definition);
  await page.goto('/#pipeline');
  await page.evaluate(() => {
    localStorage.setItem('hoppin.locale', 'en');
    localStorage.removeItem('hoppin.pipeline');
  });
  await page.reload();
  await page.getByRole('button', { name: 'Find in this folder' }).click();
  await page.getByRole('row', { name: /上書き\.toml/ }).getByRole('button', { name: 'Open' }).click();
  await expect(page.locator('.file-state')).toContainText('上書き.toml');
  const save = page.getByRole('button', { name: 'Save', exact: false }).and(page.locator('.save-file'));
  await expect(save).toBeDisabled();

  // A change is marked, and Ctrl+S writes it after asking once.
  await page.locator('.node').click();
  await page.keyboard.press('Control+d');
  await expect(page.locator('.file-state')).toContainText('Not saved');
  await expect(page.locator('.status')).toHaveAttribute('data-state', 'ok');
  await page.keyboard.press('Control+s');
  await page.getByRole('dialog').getByRole('button', { name: 'Save' }).click();
  await expect(page.locator('.file-state')).toContainText('Saved');
  expect(readFileSync(file, 'utf8').match(/\[\[steps\]\]/g)).toHaveLength(2);

  // The link to the file stays over a reload, and goes with another definition.
  await page.reload();
  await expect(page.locator('.file-state')).toContainText('上書き.toml');

  // Unsaved work: Cancel keeps it.
  await page.locator('.node[data-name="read 2"]').click();
  await page.keyboard.press('Delete');
  await expect(page.locator('.file-state')).toContainText('Not saved');
  await page.getByRole('button', { name: 'New', exact: true }).click();
  await page.getByRole('menuitem', { name: /^Pipeline/ }).click();
  await page.getByRole('dialog').getByRole('button', { name: 'Cancel' }).click();
  await expect(page.locator('.node')).toHaveCount(1);

  // Someone else changed the file: it is not written over.
  writeFileSync(file, definition);
  await page.keyboard.press('Control+s');
  await expect(page.locator('.banner.bad')).toContainText('Someone else saved this file');
  expect(readFileSync(file, 'utf8')).toBe(definition);
});
