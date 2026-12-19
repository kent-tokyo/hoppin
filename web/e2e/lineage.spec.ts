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
