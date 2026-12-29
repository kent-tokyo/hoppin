import { mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { expect, test } from '@playwright/test';

const WORK = join(import.meta.dirname, '.work');

test('transforms rows with SQL and functions', async ({ page }) => {
  mkdirSync(join(WORK, 'common'), { recursive: true });
  writeFileSync(join(WORK, 'common', 'functions.toml'), '[functions]\n"tax(x)" = "round(x * 1.1, 2)"\n');
  const pipeline = {
    kind: 'pipeline',
    name: 'sql',
    description: null,
    parameters: [],
    steps: [
      { name: 'sales', type: 'csv-input', fields: [{ key: 'file', value: '"売上.csv"' }] },
      { name: 'out', type: 'csv-output', fields: [{ key: 'file', value: '"out.csv"' }] },
    ],
    hops: [{ from: 'sales', to: 'out', when: 'rows' }],
    layout: { sales: [40, 40], out: [520, 40] },
  };
  await page.goto('/#pipeline');
  await page.evaluate((p) => {
    localStorage.setItem('hoppin.locale', 'en');
    localStorage.setItem('hoppin.pipeline', JSON.stringify(p));
  }, pipeline);
  await page.reload();

  const inspector = page.locator('.inspector');
  await inspector.getByRole('button', { name: 'Add a function', exact: true }).click();
  await inspector.getByLabel('Name and parameters').fill('double(x)');
  await inspector.getByLabel('Expression').fill('tax(x) * 2');
  await inspector.getByRole('button', { name: 'Add a function file' }).click();
  await inspector.getByLabel('Path of the function file').fill('common/functions.toml');
  await inspector.getByLabel('Path of the function file').press('Tab');

  // Added between the two steps, it starts with every column.
  await page.locator('.node[data-name="sales"]').click();
  await page.locator('.palette input').first().fill('SQL');
  await page.locator('.palette').getByText('Transform with SQL').click();
  const sql = inspector.getByRole('textbox', { name: /^SQL/ });
  await expect(sql).toHaveValue('SELECT *\nFROM input');
  await sql.fill('SELECT 店舗, SUM(double(金額)) AS total\nFROM sales\nGROUP BY 店舗');
  await sql.press('Tab');
  await expect(page.locator('.status')).toHaveAttribute('data-state', 'ok');

  const button = page.locator('.toolbar button', { hasText: 'TOML' });
  await button.click();
  const toml = page.locator('pre.toml');
  await expect(toml).toContainText('function-files = ["common/functions.toml"]');
  await expect(toml).toContainText('"double(x)" = "tax(x) * 2"');
  await expect(toml).toContainText('type = "sql"');
  await button.click();

  // Renaming the step before keeps the query working.
  await page.locator('.node[data-name="sales"]').click();
  await inspector.getByLabel('Step name').fill('all sales');
  await inspector.getByLabel('Step name').press('Tab');
  await page.locator('.node[data-name="Transform with SQL"]').click();
  await expect(sql).toHaveValue(/FROM "all sales"/);
  await inspector.getByRole('button', { name: 'Preview rows', exact: true }).click();
  const preview = page.locator('section.preview');
  await expect(preview.locator('thead')).toContainText('total');
  // (1200 + 3000) * 1.1 * 2
  await expect(preview.locator('tbody tr').filter({ hasText: '東京' })).toContainText('9240');
  if (process.env.SHOT) await page.screenshot({ path: process.env.SHOT });
});
