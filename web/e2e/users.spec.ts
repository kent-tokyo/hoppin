import { execFileSync, spawn, type ChildProcess } from 'node:child_process';
import { mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test, type Page } from '@playwright/test';

// Its own server: the shared one has no users.
const PORT = 4593;
const here = dirname(fileURLToPath(import.meta.url));
const work = join(here, '.work-users');
const exe = process.platform === 'win32' ? 'hoppin.exe' : 'hoppin';
const bin = process.env.HOPPIN_BIN ?? resolve(here, '../../target/debug', exe);
let server: ChildProcess;
let first = '';

const def = (name: string) => `name = "${name}"
[parameters]
MONTH = "202611"
[[steps]]
name = "in"
type = "csv-input"
file = "in.csv"
[[steps]]
name = "keep"
type = "filter"
condition = "amount > 1"
[[steps]]
name = "out"
type = "csv-output"
file = "${name}-\${MONTH}.csv"
`;

test.use({ baseURL: `http://127.0.0.1:${PORT}` });

test.beforeAll(async () => {
  rmSync(work, { recursive: true, force: true });
  mkdirSync(join(work, 'sales'), { recursive: true });
  writeFileSync(join(work, 'in.csv'), 'amount\n1\n2\n3\n');
  writeFileSync(join(work, 'sales/monthly.hoppin.toml'), def('monthly').replace('[parameters]', 'tags = ["closing"]\n[parameters]'));
  writeFileSync(join(work, 'payroll.hoppin.toml'), def('payroll'));
  writeFileSync(join(work, 'rates.hoppin.toml'), def('rates'));
  const out = execFileSync(bin, ['users', 'add', 'boss', '--admin', '--folder', work]).toString();
  first = /First password: (\S+)/.exec(out)![1];
  server = spawn(bin, ['serve', '--port', String(PORT), '--no-keychain', '--folder', work], { stdio: 'inherit' });
  await expect
    .poll(() => fetch(`http://127.0.0.1:${PORT}/api/health`).then((r) => r.ok, () => false), { timeout: 20_000 })
    .toBe(true);
});
test.afterAll(() => {
  server?.kill();
});

async function signIn(page: Page, name: string, password: string, next: string) {
  await page.goto('/');
  await page.getByLabel('User name').fill(name);
  await page.getByLabel('Password', { exact: true }).fill(password);
  await page.getByRole('button', { name: 'Sign in' }).click();
  await page.getByLabel('Current password').fill(password);
  await page.getByLabel('New password', { exact: false }).first().fill(next);
  await page.getByLabel('New password again').fill(next);
  await page.getByRole('main').getByRole('button', { name: 'Change password' }).click();
}

test('an administrator gives a role, and its user can do that and no more', async ({ page, browser }) => {
  page.on('dialog', (d) => d.accept());
  await signIn(page, 'boss', first, 'a long password');
  await page.getByRole('link', { name: 'Settings' }).click();

  await page.getByRole('button', { name: 'Add a role' }).click();
  await page.getByLabel('Role name').fill('sales');
  await page.getByLabel('Run: Folder sales').check();
  await page.getByLabel('Edit: rates.hoppin.toml').check();
  await expect(page.getByLabel('View: rates.hoppin.toml')).toBeChecked();
  await expect(page.getByLabel('Run: rates.hoppin.toml')).not.toBeChecked();
  await page.getByLabel('Parameters they may set').fill('MONTH');
  await page.getByRole('button', { name: 'Save' }).last().click();
  await expect(page.getByText('2 entries')).toBeVisible();

  const add = page.getByRole('form', { name: 'Add a user' });
  await add.getByLabel('User name').fill('tanaka');
  await add.getByLabel('sales').check();
  await add.getByRole('button', { name: 'Add' }).click();
  const password = await page.locator('.password').innerText();

  const theirs = await browser.newContext({ baseURL: `http://127.0.0.1:${PORT}`, locale: 'en-US' });
  const t = await theirs.newPage();
  t.on('dialog', (d) => d.accept());
  await signIn(t, 'tanaka', password, 'another password');
  await expect(t.getByRole('heading', { name: 'Workflows' })).toBeVisible();
  await expect(t.getByRole('link', { name: 'Settings' })).toHaveCount(0);
  await expect(t.getByText('payroll')).toHaveCount(0);

  // Run without seeing the definition.
  const monthly = t.locator('.files li', { hasText: 'monthly' });
  await expect(monthly.getByRole('button', { name: /View|Edit/ })).toHaveCount(0);
  await monthly.getByRole('button', { name: 'Run' }).click();
  await monthly.getByLabel('MONTH').fill('202612');
  await monthly.getByRole('button', { name: 'Run now' }).click();
  await expect(t.getByRole('row', { name: /monthly.*tanaka/ })).toContainText('Finished', { timeout: 15_000 });
  expect(readFileSync(join(work, 'monthly-202612.csv'), 'utf8')).toContain('3');

  // Their list can be searched and filtered, without giving steps away.
  await expect(monthly).toContainText('Last run: Finished');
  await t.getByRole('searchbox').fill('filter');
  await expect(t.getByText('Nothing matches')).toBeVisible();
  await t.getByRole('searchbox').fill('');
  await t.getByLabel('Tags').selectOption('closing');
  await expect(t.locator('.files li')).toHaveCount(1);
  await t.getByLabel('Tags').selectOption('');
  expect((await t.request.get('/api/library')).status()).toBe(403);
  for (const [url, data] of [
    ['tags', { path: 'rates.hoppin.toml', tags: ['x'] }],
    ['move', { path: 'rates.hoppin.toml', folder: 'sales', confirm: true }],
  ] as const) {
    expect((await t.request.post(`/api/pipeline/files/${url}`, { data })).status()).toBe(403);
  }

  // Edit without running: the steps on rows, not the files.
  const rates = t.locator('.files li', { hasText: 'rates' });
  await expect(rates.getByRole('button', { name: 'Run' })).toHaveCount(0);
  await rates.getByRole('button', { name: 'Edit' }).click();
  await expect(t.getByRole('button', { name: 'Schedules' })).toHaveCount(0);
  await t.locator('.node[data-name="out"]').click();
  await expect(t.locator('.inspector').getByRole('textbox').last()).toBeDisabled();
  await t.locator('.node[data-name="keep"]').click();
  await t.locator('.inspector').getByRole('textbox', { name: 'condition', exact: false }).first().fill('amount > 2');
  await t.keyboard.press('Tab');
  await t.getByRole('button', { name: 'Save to file' }).click();
  await expect(t.getByText('Saved.')).toBeVisible();
  expect(readFileSync(join(work, 'rates.hoppin.toml'), 'utf8')).toContain('amount > 2');

  // The administrator sees who ran it.
  await page.getByRole('link', { name: 'Workflows' }).click();
  await expect(page.getByRole('row', { name: /monthly.*tanaka/ })).toBeVisible();
  if (process.env.SHOTS) {
    await t.getByRole('button', { name: 'Back to the list' }).click();
    for (const [p, name] of [[page, 'admin'], [t, 'user']] as const) {
      await p.getByRole('combobox').first().selectOption('ja');
      await p.screenshot({ path: `${process.env.SHOTS}/${name}-list.png`, fullPage: true });
    }
    await page.locator('.gear').click();
    await page.locator('.role', { hasText: 'sales' }).getByRole('button', { name: '編集' }).click();
    await page.screenshot({ path: `${process.env.SHOTS}/admin-settings.png`, fullPage: true });
    await t.getByRole('button', { name: '編集' }).click();
    await t.locator('.node[data-name="keep"]').click();
    await t.screenshot({ path: `${process.env.SHOTS}/user-edit.png`, fullPage: true });
  }
  // With approval on, their change waits and an administrator approves it.
  await page.goto('/#/approvals');
  await page.getByLabel('Folders that need approval').fill('*');
  await page.getByRole('button', { name: 'Save folders' }).click();
  await expect(page.getByText('Folders saved.')).toBeVisible();
  await t.locator('.node[data-name="keep"]').click();
  await t.locator('.inspector').getByRole('textbox', { name: 'condition', exact: false }).first().fill('amount > 0');
  await t.keyboard.press('Tab');
  await t.getByRole('button', { name: 'Save to file' }).click();
  await expect(t.getByText(/Sent for approval/)).toBeVisible();
  expect(readFileSync(join(work, 'rates.hoppin.toml'), 'utf8')).toContain('amount > 2');
  await page.reload();
  await page.getByRole('button', { name: /rates\.hoppin\.toml/ }).click();
  await expect(page.getByRole('group', { name: 'rates.hoppin.toml' })).toContainText('amount > 0');
  await page.getByRole('button', { name: 'Approve' }).click();
  await expect(page.getByText('Approved and written.')).toBeVisible();
  expect(readFileSync(join(work, 'rates.hoppin.toml'), 'utf8')).toContain('amount > 0');

  await t.getByRole('button', { name: /Sign out|ログアウト/ }).click();
  await expect(t.getByRole('button', { name: /Sign in|ログイン/ })).toBeVisible();
  await theirs.close();
});
