import { execFileSync } from 'node:child_process';
import { writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test } from '@playwright/test';

const here = dirname(fileURLToPath(import.meta.url));
const work = join(here, '.work');
const exe = process.platform === 'win32' ? 'hoppin.exe' : 'hoppin';
const bin = process.env.HOPPIN_BIN ?? resolve(here, '../../target/debug', exe);

test('runs a checks file and shows each verdict', async ({ page }) => {
  writeFileSync(join(work, 'verify-job.toml'), '[[steps]]\nname = "in"\ntype = "csv-input"\nfile = "売上.csv"\n\n[[steps]]\nname = "out"\ntype = "csv-output"\nfile = "verify-out.csv"\n');
  const report = execFileSync(bin, ['run', '--json', 'verify-job.toml'], { cwd: work });
  writeFileSync(join(work, 'run-a.json'), report);
  writeFileSync(join(work, 'run-b.json'), report);
  writeFileSync(join(work, 'old.csv'), 'id,amount\n1,10\n');
  writeFileSync(join(work, 'new.csv'), 'id,amount\n1,11\n');
  writeFileSync(join(work, 'checks.toml'), '[runs]\nbefore = "run-a.json"\nafter = "run-b.json"\n\n[[csv]]\nbefore = "old.csv"\nafter = "new.csv"\n');

  await page.goto('/#/output-compare');
  await page.evaluate(() => localStorage.setItem('hoppin.locale', 'en'));
  await page.reload();
  const panel = page.getByRole('region', { name: 'Verify a migration' });
  await panel.getByLabel('Checks file').fill('');
  await panel.getByRole('button', { name: 'Choose a file' }).click();
  await page.getByRole('dialog').getByRole('button', { name: 'checks.toml', exact: true }).click();
  await expect(panel.getByLabel('Checks file')).toHaveValue('checks.toml');
  await panel.getByRole('button', { name: 'Run checks' }).click();
  await expect(panel.getByRole('status')).toHaveText('Different');
  await expect(panel.getByRole('row', { name: /runs/ })).toContainText('Incomplete');
  await expect(panel.getByRole('row', { name: /csv\[0\]/ })).toContainText('Different');

  await panel.getByLabel('Checks file').fill('../checks.toml');
  await panel.getByRole('button', { name: 'Run checks' }).click();
  await expect(panel.getByRole('alert')).toContainText('give a .toml checks file');
});
