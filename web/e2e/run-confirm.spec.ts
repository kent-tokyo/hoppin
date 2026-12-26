import { expect, test } from '@playwright/test';

test('asks in the page before a run, naming what is written', async ({ page }) => {
  await page.goto('/#pipeline');
  await page.evaluate(() => {
    localStorage.setItem('hoppin.locale', 'en');
    localStorage.removeItem('hoppin.pipeline');
  });
  await page.reload();
  await page.getByRole('button', { name: 'Clean a CSV file' }).click();
  await expect(page.locator('.status')).toHaveAttribute('data-state', 'ok');
  const run = page.locator('.toolbar').getByRole('button', { name: 'Run', exact: true });
  await run.click();
  const dialog = page.getByRole('dialog');
  await expect(dialog.locator('li')).toContainText(['.csv']);
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  await expect(dialog).toBeHidden();
  await expect(page.locator('.banner')).toHaveCount(0);
});
