import { expect, test } from '@playwright/test';

test('picks an input file from the folder hoppin serve runs in', async ({ page }) => {
  await page.goto('/#pipeline');
  await page.evaluate(() => {
    localStorage.setItem('hoppin.locale', 'en');
    localStorage.removeItem('hoppin.pipeline');
  });
  await page.reload();
  await page.getByRole('navigation', { name: 'Steps' }).getByRole('button', { name: 'CSV input' }).click();
  await page.locator('.inspector').getByRole('button', { name: 'Choose a file' }).click();
  const dialog = page.getByRole('dialog', { name: 'Choose a file' });
  await dialog.getByRole('searchbox').fill('売上.c');
  await dialog.getByRole('button', { name: '売上.csv' }).click();
  await expect(dialog).toBeHidden();
  await expect(page.locator('.inspector label.field', { hasText: 'file' }).first().locator('input')).toHaveValue('売上.csv');
  await expect(page.locator('.status')).toHaveAttribute('data-state', 'ok');
});

test('a checked file starts a pipeline that reads it the same way', async ({ page }) => {
  await page.goto('/#inspect');
  await page.evaluate(() => {
    localStorage.setItem('hoppin.locale', 'en');
    // Left over from a file opened before: the new pipeline is not that file.
    localStorage.setItem('hoppin.pipeline', JSON.stringify({ steps: [], linked_file: { path: 'a.toml', version: '1', saved: '' } }));
  });
  await page.reload();
  await page.locator('input[type=file]').setInputFiles({ name: '売上.csv', mimeType: 'text/csv', buffer: Buffer.from('店舗,金額\n東京,1200\n') });
  await page.getByRole('button', { name: 'Make a pipeline' }).click();
  await expect(page.locator('.node')).toHaveCount(1);
  await expect(page.locator('.status')).toHaveAttribute('data-state', 'ok');
  const saved = await page.evaluate(() => localStorage.getItem('hoppin.pipeline'));
  expect(saved).toContain('csv-input');
  expect(saved).not.toContain('linked_file');
  expect(saved).toContain('売上.csv');
});
