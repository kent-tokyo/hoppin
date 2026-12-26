import { mkdirSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test } from '@playwright/test';

const work = join(dirname(fileURLToPath(import.meta.url)), '.work');

test('shows what depends on what and follows a column across files', async ({ page }) => {
  mkdirSync(join(work, 'map'), { recursive: true });
  writeFileSync(
    join(work, 'map/load.hoppin.toml'),
    'name = "Map load"\n[[steps]]\nname = "in"\ntype = "data-grid"\ncolumns = ["amount"]\nrows = [["1"]]\n[[steps]]\nname = "rename"\ntype = "rename"\ncolumns = { amount = "total" }\n[[steps]]\nname = "out"\ntype = "csv-output"\nfile = "map/staging.csv"\n',
  );
  writeFileSync(
    join(work, 'map/report.hoppin.toml'),
    'name = "Map report"\n[[steps]]\nname = "read"\ntype = "csv-input"\nfile = "map/staging.csv"\n[[steps]]\nname = "write"\ntype = "csv-output"\nfile = "map/report.csv"\n',
  );
  await page.goto('/#/map');
  await page.evaluate(() => localStorage.setItem('hoppin.locale', 'en'));
  await page.reload();
  const view = page.getByRole('region', { name: 'How jobs and data connect' });
  await view.getByRole('searchbox').fill('Map load');
  const load = view.getByRole('button', { name: /^Pipeline: Map load/ });
  await expect(view.getByRole('button', { name: /^Files: staging\.csv/ })).toBeVisible();
  await load.click();
  const details = view.getByRole('complementary', { name: 'Details' });
  await expect(details.getByRole('button', { name: 'Map report' })).toBeVisible();

  await view.getByRole('button', { name: /^Pipeline: Map report/ }).click();
  await details.getByLabel('Column').fill('total');
  await details.getByRole('button', { name: 'Follow' }).click();
  await expect(details.getByText('map/load.hoppin.toml')).toBeVisible();
  await expect(details.getByText('in.amount')).toBeVisible();

  await view.getByRole('button', { name: 'Job dependencies' }).click();
  await expect(view.getByRole('button', { name: /staging\.csv/ })).toHaveCount(0);
  await expect(view.getByRole('button', { name: /^Pipeline: Map report/ })).toBeVisible();
  await page.screenshot({ path: 'e2e/.work/map.png' });
});
