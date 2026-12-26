import { expect, test } from '@playwright/test';

test('step timing is opt-in and shown for a completed run', async ({ page }) => {
  const pipeline = {
    kind: 'pipeline', name: 'Timing', description: null, parameters: [],
    steps: [
      { name: 'Source', type: 'csv-input', fields: [{ key: 'file', value: '"売上.csv"' }] },
      { name: 'Filter', type: 'filter', fields: [{ key: 'condition', value: '"金額 > 1000"' }] },
      { name: 'Output', type: 'csv-output', fields: [{ key: 'file', value: '"timing.csv"' }] },
    ],
    hops: [{ from: 'Source', to: 'Filter', when: 'rows' }, { from: 'Filter', to: 'Output', when: 'rows' }], layout: {},
  };
  await page.goto('/#pipeline');
  await page.evaluate((p) => { localStorage.setItem('hoppin.locale', 'en'); localStorage.setItem('hoppin.pipeline', JSON.stringify(p)); }, pipeline);
  await page.reload();
  await expect(page.locator('.status')).toHaveAttribute('data-state', 'ok');
  await page.locator('.more-menu > summary').click();
  const toggle = page.getByLabel('Measure step time');
  await expect(toggle).not.toBeChecked();
  await toggle.check();
  page.on('dialog', (dialog) => dialog.accept());
  await page.getByRole('button', { name: 'Run', exact: true }).first().click();
  await page.getByRole('dialog').getByRole('button', { name: 'Run', exact: true }).click();
  await expect(page.locator('.node[data-name="Source"]')).toContainText('Processing:');
  await expect(page.locator('.node[data-name="Filter"]')).toContainText('Processing:');
  await expect(page.locator('.node[data-name="Output"]')).toContainText('Processing:');
});
