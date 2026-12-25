import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test } from '@playwright/test';

const work = join(dirname(fileURLToPath(import.meta.url)), '.work');
const def = (name: string, top = '', file = '/data/in.csv') =>
  `# keep me\nname = "${name}"\n${top}\n[[steps]]\nname = "in"\ntype = "csv-input"\nfile = "${file}"\n\n[[steps]]\nname = "out"\ntype = "csv-output"\nfile = "/data/out.csv"\n`;

test('finds, sorts, tags and moves files', async ({ page }) => {
  mkdirSync(join(work, 'store/経理'), { recursive: true });
  writeFileSync(join(work, 'store/経理/monthly.hoppin.toml'), def('Lib sales 10', 'tags = ["月次", "経理"]\n'));
  writeFileSync(join(work, 'store/経理/daily.hoppin.toml'), def('Lib sales 2', 'tags = ["日次"]\n'));
  writeFileSync(join(work, 'store/stock.hoppin.toml'), def('Lib stock', '', 'in/stock.csv'));
  writeFileSync(join(work, 'store/job.hoppin.toml'), '[[actions]]\nname = "x"\ntype = "pipeline"\nfile = "stock.hoppin.toml"\n');

  await page.goto('/#/library');
  await page.evaluate(() => {
    localStorage.setItem('hoppin.locale', 'en');
    localStorage.removeItem('hoppin.pipeline');
  });
  await page.reload();
  const view = page.getByRole('region', { name: 'Pipelines and workflows' });
  const names = view.locator('tbody .name');
  const search = view.getByRole('searchbox');

  // Words, then a folder, then a tag; numbers in names sort by value.
  await search.fill('Lib');
  await expect(names).toHaveText(['Lib sales 2', 'Lib sales 10', 'Lib stock']);
  await view.getByRole('button', { name: /^Name/ }).click();
  await expect(names).toHaveText(['Lib stock', 'Lib sales 10', 'Lib sales 2']);
  await view.getByRole('navigation', { name: 'Folders' }).getByRole('button', { name: /経理/ }).click();
  await expect(names).toHaveCount(2);
  await view.getByRole('group', { name: 'Tags' }).getByRole('button', { name: /月次/ }).click();
  await expect(names).toHaveText(['Lib sales 10']);
  await expect(view.getByRole('status')).toContainText('1 of');

  // Tags are written into the file, and nothing else changes.
  await view.getByRole('button', { name: 'Edit tags: Lib sales 10' }).click();
  await view.getByLabel('Tags, separated by commas').fill('月次、決算');
  await view.getByRole('button', { name: 'Save' }).click();
  await expect(view.locator('tbody').getByRole('button', { name: '決算' })).toBeVisible();
  expect(readFileSync(join(work, 'store/経理/monthly.hoppin.toml'), 'utf8')).toBe(
    def('Lib sales 10', 'tags = ["月次", "決算"]\n'),
  );

  // A move that may break something asks first.
  await view.getByRole('button', { name: 'Clear filters' }).click();
  await search.fill('Lib stock');
  await view.getByRole('button', { name: 'Move: Lib stock' }).click();
  await view.getByLabel(/Folder to move it to/).fill('store/倉庫');
  await view.getByRole('button', { name: 'Move', exact: true }).click();
  await expect(view.getByRole('alert')).toContainText('store/job.hoppin.toml');
  await expect(view.getByRole('alert')).toContainText('in/stock.csv');
  expect(existsSync(join(work, 'store/stock.hoppin.toml'))).toBe(true);
  await view.getByRole('button', { name: 'Move anyway' }).click();
  await expect(view.getByText('store/倉庫/stock.hoppin.toml')).toBeVisible();
  expect(existsSync(join(work, 'store/倉庫/stock.hoppin.toml'))).toBe(true);

  // Opens in the editor with its tags; the filters are kept.
  await search.fill('Lib sales 10');
  await names.first().click();
  await expect(page.getByRole('textbox', { name: 'Tags' })).toHaveValue('月次, 決算');
  await page.getByRole('link', { name: 'Library' }).click();
  await expect(search).toHaveValue('Lib sales 10');
});

test('shows and filters by the last run', async ({ page, request }) => {
  writeFileSync(join(work, 'lib-run.toml'), def('Lib broken run', '', '/no/such/file.csv'));
  const opened = await (await request.get('/api/pipeline/file?path=lib-run.toml')).json();
  const { id } = await (await request.post('/api/pipeline/run', { data: { pipeline: opened.pipeline, secrets: [] } })).json();
  await expect.poll(async () => (await (await request.get(`/api/pipeline/run/${id}`)).json()).done).toBe(true);

  await page.goto('/#/library');
  await page.evaluate(() => localStorage.setItem('hoppin.locale', 'en'));
  await page.reload();
  const view = page.getByRole('region', { name: 'Pipelines and workflows' });
  const row = view.getByRole('row', { name: /Lib broken run/ });
  await view.getByLabel('Last result').selectOption('failed');
  await expect(row).toContainText('Failed');
  await view.getByLabel('Last result').selectOption('never');
  await expect(row).toHaveCount(0);
});
