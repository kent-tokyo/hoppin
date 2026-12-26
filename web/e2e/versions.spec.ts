import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test } from '@playwright/test';

const work = join(dirname(fileURLToPath(import.meta.url)), '.work');
const def = (out: string) =>
  `name = "Versioned"\n\n[[steps]]\nname = "in"\ntype = "csv-input"\nfile = "/data/in.csv"\n\n[[steps]]\nname = "out"\ntype = "csv-output"\nfile = "${out}"\n`;

test('keeps versions of a file, shows what changed and restores one', async ({ page }) => {
  const file = join(work, 'ver/versioned.hoppin.toml');
  mkdirSync(join(work, 'ver'), { recursive: true });
  writeFileSync(file, def('/data/one.csv'));
  await page.goto('/#/library');
  await page.evaluate(() => localStorage.setItem('hoppin.locale', 'en'));
  await page.reload();
  const view = page.getByRole('region', { name: 'Pipelines and workflows' });
  await view.getByRole('searchbox').fill('Versioned');
  const open = view.getByRole('button', { name: 'Versions: Versioned' });
  await open.click();
  const panel = view.getByRole('group', { name: 'Versions', exact: true });
  await expect(panel.getByText('changed outside the Web UI')).toHaveCount(1);
  await panel.getByRole('button', { name: 'Cancel' }).click();

  writeFileSync(file, def('/data/two.csv'));
  await open.click();
  await expect(panel.getByText('changed outside the Web UI')).toHaveCount(2);
  await panel.locator('.list button').first().click();
  await expect(panel.getByText('Step “out” changed: file')).toBeVisible();
  await panel.locator('.list button').last().click();
  await panel.getByRole('button', { name: 'Restore this version' }).click();
  await panel.getByRole('button', { name: 'Restore this version' }).click();
  await expect(panel.getByText(/restored/)).toBeVisible();
  expect(readFileSync(file, 'utf8')).toBe(def('/data/one.csv'));
  await panel.locator('.list button').nth(1).click();
  await page.screenshot({ path: 'e2e/.work/versions.png' });

  // The restore is in the audit log.
  await page.goto('/#/audit');
  await expect(page.getByRole('cell', { name: 'Restored a version' }).first()).toBeVisible();
});
