import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test } from '@playwright/test';

const work = join(dirname(fileURLToPath(import.meta.url)), '.work');
const def = (mode: string, out: string) =>
  `name = "Promoted"\n\n[parameters]\nMODE = "${mode}"\n\n[[steps]]\nname = "in"\ntype = "csv-input"\nfile = "/data/in.csv"\n\n[[steps]]\nname = "out"\ntype = "csv-output"\nfile = "${out}"\n`;

test('moves a definition by a bundle and keeps the values of this server', async ({ page }) => {
  const file = join(work, 'prom/promoted.hoppin.toml');
  mkdirSync(join(work, 'prom'), { recursive: true });
  writeFileSync(file, def('dev', '/data/new.csv'));
  await page.goto('/#/promote');
  await page.evaluate(() => localStorage.setItem('hoppin.locale', 'en'));
  await page.reload();
  const view = page.getByRole('region', { name: 'Move between environments' });
  await view.getByLabel('prom/promoted.hoppin.toml').check();
  const download = page.waitForEvent('download');
  await view.getByRole('button', { name: 'Download bundle' }).click();
  const bundle = readFileSync(await (await download).path());

  // The other environment has an older step and its own value.
  writeFileSync(file, def('prod', '/data/old.csv'));
  await view.getByLabel('Bundle file').setInputFiles({ name: 'hoppin-bundle.json', mimeType: 'application/json', buffer: bundle });
  const planned = view.getByRole('group', { name: 'prom/promoted.hoppin.toml' });
  await expect(planned).toContainText('Changed');
  await expect(planned.locator('pre')).toContainText('/data/new.csv');
  await view.getByRole('button', { name: 'Apply', exact: true }).click();
  await view.getByRole('button', { name: 'Apply', exact: true }).click();
  await expect(view.getByRole('status')).toContainText('1 files written');
  expect(readFileSync(file, 'utf8')).toBe(def('prod', '/data/new.csv'));
});
