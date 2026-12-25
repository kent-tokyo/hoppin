import { expect, test } from '@playwright/test';

test('compares captured and current definitions and marks a stale comparison', async ({ page }) => {
  await page.goto('/#pipeline');
  await page.evaluate(() => {
    localStorage.setItem('hoppin.locale', 'en');
    localStorage.setItem('hoppin.pipeline', JSON.stringify({
      kind: 'pipeline', name: 'Sales', description: null, parameters: [],
      steps: [{name: 'Input', type: 'csv-input', fields: [{key: 'file', value: '"input.csv"'}]}],
      hops: [], layout: {Input: [40, 40]},
    }));
  });
  await page.reload();
  await expect(page.locator('.status')).toHaveAttribute('data-state', 'ok');
  await page.locator('.more-menu > summary').click();
  await page.getByRole('button', {name: 'Definition diff'}).click();
  const panel = page.getByRole('region', {name: 'Definition diff'});
  await panel.getByRole('button', {name: 'Capture baseline'}).click();
  await expect(panel).toContainText('Baseline captured.');
  await page.locator('.node[data-name="Input"]').click();
  const name = page.locator('.inspector label.field', {hasText: 'Step name'}).locator('input');
  await name.fill('New input');
  await name.press('Enter');
  await panel.getByRole('button', {name: 'Compare current'}).click();
  await expect(panel.locator('.removed').filter({hasText: 'name = "Input"'})).toBeVisible();
  await expect(panel.locator('.added').filter({hasText: 'name = "New input"'})).toBeVisible();
  await name.fill('Another input');
  await name.press('Enter');
  await expect(panel).toContainText('The editor changed since this comparison.');
  await panel.getByRole('button', {name: 'Compare current'}).click();
  await expect(panel.locator('.added').filter({hasText: 'name = "Another input"'})).toBeVisible();
  await expect(panel).not.toContainText('The editor changed since this comparison.');
});
