import { expect, test } from '@playwright/test';

test('shows connected branches and navigates between steps', async ({ page }) => {
  const pipeline = {
    kind: 'pipeline', name: 'Lineage', description: null, parameters: [],
    steps: ['A', 'B', 'Join', 'Filter', 'Yes', 'No', 'Other'].map((name) => ({ name, type: 'calc', fields: [] })),
    hops: [
      { from: 'A', to: 'Join', when: 'rows' }, { from: 'B', to: 'Join', when: 'rows' },
      { from: 'Join', to: 'Filter', when: 'rows' }, { from: 'Filter', to: 'Yes', when: 'true' },
      { from: 'Filter', to: 'No', when: 'false' },
    ], layout: {},
  };
  await page.goto('/#pipeline');
  await page.evaluate((p) => {
    localStorage.setItem('hoppin.locale', 'en');
    localStorage.setItem('hoppin.pipeline', JSON.stringify(p));
  }, pipeline);
  await page.reload();
  await page.locator('.node[data-name="Join"]').click();
  const flow = page.locator('details.lineage');
  await flow.locator('summary').click();
  await expect(flow).toContainText('A → Join');
  await expect(flow).toContainText('B → Join');
  await expect(flow).toContainText('Filter → Yes (Rows that match)');
  await expect(flow).toContainText('Filter → No (Rows that do not match)');
  await expect(flow).not.toContainText('Other');
  await flow.getByRole('button', { name: 'Filter', exact: true }).first().click();
  await expect(page.locator('.node.selected')).toHaveAttribute('data-name', 'Filter');
});

test('traces column dependencies without reading input files', async ({ page }) => {
  const pipeline = {
    kind: 'pipeline', name: 'Column lineage', description: null, parameters: [],
    steps: [
      { name: 'Input', type: 'csv-input', fields: [{ key: 'file', value: '"missing-input.csv"' }] },
      { name: 'Rename', type: 'rename', fields: [{ key: 'columns', value: '{ price = "unit" }' }] },
      { name: 'Calculate', type: 'calc', fields: [{ key: 'columns', value: '{ subtotal = "unit * quantity", total = "subtotal + unit" }' }] },
      { name: 'Output', type: 'csv-output', fields: [{ key: 'file', value: '"never-written.csv"' }] },
    ], hops: [], layout: {},
  };
  await page.goto('/#pipeline');
  await page.evaluate((p) => {
    localStorage.setItem('hoppin.locale', 'en');
    localStorage.setItem('hoppin.pipeline', JSON.stringify(p));
  }, pipeline);
  await page.reload();
  await page.locator('.node[data-name="Calculate"]').click();
  const flow = page.locator('details.lineage');
  await flow.locator('summary').click();
  await flow.getByLabel('Column name').fill('total');
  await flow.getByRole('button', { name: 'Trace', exact: true }).click();
  const results = flow.locator('.column-trace-results');
  await expect(results).toContainText('Calculated here');
  await expect(results).toContainText('Input · price');
  await expect(results).toContainText('Input · quantity');
  await expect(results).toContainText('Possible input column; schema not checked');
  await expect(results).not.toContainText('subtotal');
  await flow.getByLabel('Column name').fill('quantity');
  await expect(results).toHaveCount(0);
  await flow.getByLabel('Column name').fill('total');
  await expect(results).toBeVisible();
  await page.locator('.node[data-name="Input"]').click();
  const name = page.locator('.inspector label.field', { hasText: 'Step name' }).locator('input');
  await name.fill('Renamed input');
  await name.blur();
  await page.locator('.node[data-name="Calculate"]').click();
  if (!(await flow.evaluate((element) => (element as HTMLDetailsElement).open))) await flow.locator('summary').click();
  await expect(flow).toContainText('The pipeline changed. Trace again.');
});
