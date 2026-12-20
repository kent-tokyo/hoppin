import { expect, test } from '@playwright/test';

test('compares local outputs and rejects invalid UTF-8', async ({ page }) => {
  await page.goto('/#/output-compare');
  await page.evaluate(() => localStorage.setItem('hoppin.locale', 'en'));
  await page.reload();
  await expect(page.getByRole('heading', { name: 'Compare UTF-8 text outputs' })).toBeVisible();
  const before = page.getByLabel('Before', { exact: true });
  const after = page.getByLabel('After', { exact: true });
  const compare = page.getByRole('button', { name: 'Compare', exact: true });
  await before.setInputFiles({ name: 'before.csv', mimeType: 'text/csv', buffer: Buffer.from('name,value\r\n東京,1\r\n') });
  await after.setInputFiles({ name: 'after.csv', mimeType: 'text/csv', buffer: Buffer.from('name,value\n東京,2') });
  await compare.click();
  await expect(page.getByRole('status')).toContainText('Different lines: 2. Showing 2.');
  await expect(page.getByRole('row', {name: /2 東京,1 東京,2/})).toBeVisible();
  await expect(page.getByRole('row', {name: /3 Not present/})).toBeVisible();
  await after.setInputFiles({ name: 'bad.csv', mimeType: 'text/csv', buffer: Buffer.from([0xff, 0xfe]) });
  await expect(page.getByRole('status')).toHaveCount(0);
  await compare.click();
  await expect(page.getByRole('alert')).toHaveText('Files must be valid UTF-8.');
});

test('comparison controls work at phone width', async ({ page }) => {
  await page.setViewportSize({width: 390, height: 844});
  await page.goto('/#/output-compare');
  await expect(page.locator('input[type=file]')).toHaveCount(2);
  await expect(page.locator('main')).toBeVisible();
});
