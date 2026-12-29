import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { expect, test, type Page } from '@playwright/test';

const WORK = join(import.meta.dirname, '.work');
const field = (key: string, value: string) => ({ key, value });

/** csv-input → `step` → csv-output, opened as the saved copy. */
async function openWith(page: Page, type: string, fields: { key: string; value: string }[]) {
  const pipeline = {
    kind: 'pipeline',
    name: 'builders',
    description: null,
    parameters: [],
    steps: [
      { name: 'read', type: 'csv-input', fields: [field('file', '"売上.csv"')] },
      { name: 'mid', type, fields },
      { name: 'out', type: 'csv-output', fields: [field('file', '"out.csv"')] },
    ],
    hops: [{ from: 'read', to: 'mid', when: 'rows' }, { from: 'mid', to: 'out', when: 'rows' }],
    layout: { read: [40, 40], mid: [280, 40], out: [520, 40] },
  };
  await page.goto('/#pipeline');
  await page.evaluate((p) => {
    localStorage.setItem('hoppin.locale', 'en');
    localStorage.setItem('hoppin.pipeline', JSON.stringify(p));
  }, pipeline);
  await page.reload();
  await page.locator('.node[data-name="mid"]').click();
}

async function toml(page: Page): Promise<string> {
  const button = page.locator('.toolbar button', { hasText: 'TOML' });
  if ((await button.getAttribute('aria-pressed')) !== 'true') await button.click();
  return page.locator('pre.toml').innerText();
}

test('builds a filter condition from rows', async ({ page }) => {
  await openWith(page, 'filter', []);
  const box = page.getByRole('region', { name: 'Choose the rows to keep' });
  // The column names are read without being asked: the input is a local file.
  await expect(box.locator('datalist option[value="金額"]')).toHaveCount(1);
  await box.getByRole('combobox', { name: 'Column', exact: true }).fill('金額');
  await box.getByRole('combobox', { name: 'Column', exact: true }).press('Tab');
  await box.getByRole('combobox', { name: 'Comparison' }).selectOption('>');
  await box.getByRole('textbox', { name: 'Value' }).fill('1000');
  await box.getByRole('textbox', { name: 'Value' }).press('Tab');
  await expect.poll(() => toml(page)).toContain('condition = "金額 > 1000"');
  await expect(page.locator('.status')).toHaveAttribute('data-state', 'ok');
});

test('keeps a condition the rows cannot show as typed', async ({ page }) => {
  await openWith(page, 'filter', [field('condition', '"(金額 > 1 or 金額 < 0) and 店舗 = \'東京\'"')]);
  await expect(page.getByText('more detailed than these rows can show')).toBeVisible();
  await expect.poll(() => toml(page)).toContain("(金額 > 1 or 金額 < 0) and 店舗 = '東京'");
});

test('sets totals per group and a sort order from rows', async ({ page }) => {
  await openWith(page, 'group-by', []);
  const box = page.getByRole('region', { name: 'Totals per group' });
  await box.getByRole('combobox', { name: 'Group by these columns' }).fill('店舗');
  await box.getByRole('combobox', { name: 'Group by these columns' }).press('Tab');
  await box.getByRole('combobox', { name: 'Column', exact: true }).fill('金額');
  await box.getByRole('combobox', { name: 'Column', exact: true }).press('Tab');
  await expect.poll(() => toml(page)).toContain('aggregates = { "金額_sum" = "sum(金額)" }');
  await expect(page.locator('.status')).toHaveAttribute('data-state', 'ok');

  await openWith(page, 'sort', []);
  const sort = page.getByRole('region', { name: 'Sort order' });
  await sort.getByRole('combobox', { name: 'Column', exact: true }).fill('金額');
  await sort.getByRole('combobox', { name: 'Column', exact: true }).press('Tab');
  await sort.getByRole('combobox', { name: 'Direction' }).selectOption('desc');
  await expect.poll(() => toml(page)).toContain('columns = ["金額 desc"]');
});

test('says a missing setting in the interface language, with the original folded away', async ({ page }) => {
  await openWith(page, 'filter', []);
  await expect(page.locator('.banner')).toContainText('Step “mid”: set “Condition”.');
  await page.locator('.problem-detail summary').click();
  await expect(page.locator('.problem-detail p')).toContainText('needs `condition`');
});

test('shows coming runs in the library and opens the schedule form for a file', async ({ page, request }) => {
  writeFileSync(
    join(WORK, 'nightly.toml'),
    'name = "nightly job"\n[[steps]]\nname = "in"\ntype = "csv-input"\nfile = "売上.csv"\n[[steps]]\nname = "out"\ntype = "csv-output"\nfile = "nightly-out.csv"\n',
  );
  await page.goto('/#/library');
  await page.evaluate(() => localStorage.setItem('hoppin.locale', 'en'));
  await page.reload();
  await page.getByRole('button', { name: 'Schedule: nightly job' }).click();
  await expect(page).toHaveURL(/#pipeline/);
  await expect(page.getByRole('textbox', { name: 'Name', exact: false }).first()).toBeVisible();
});

test('offers the column names of both sides for join keys', async ({ page }) => {
  await page.goto('/#pipeline');
  await page.evaluate((p) => {
    localStorage.setItem('hoppin.locale', 'en');
    localStorage.setItem('hoppin.pipeline', JSON.stringify(p));
  }, {
    kind: 'pipeline', name: 'joined', description: null, parameters: [],
    steps: [
      { name: 'a', type: 'csv-input', fields: [field('file', '"売上.csv"')] },
      { name: 'b', type: 'csv-input', fields: [field('file', '"売上.csv"')] },
      { name: 'both', type: 'join', fields: [field('left', '"a"'), field('right', '"b"')] },
    ],
    hops: [{ from: 'a', to: 'both', when: 'rows' }, { from: 'b', to: 'both', when: 'rows' }],
    layout: { a: [40, 40], b: [40, 200], both: [320, 120] },
  });
  await page.reload();
  await page.locator('.node[data-name="both"]').click();
  await expect(page.locator('datalist#join-main-both option[value="店舗"]')).toHaveCount(1);
  await expect(page.locator('datalist#join-ref-both option[value="金額"]')).toHaveCount(1);
});

test('shrinks the map to its width', async ({ page }) => {
  writeFileSync(
    join(WORK, 'mapfit.toml'),
    'name = "mapfit"\n' + ['one', 'two'].map((n) => `[[steps]]\nname = "${n}"\ntype = "csv-input"\nfile = "売上.csv"\n`).join('') +
      '[[steps]]\nname = "o"\ntype = "csv-output"\nfile = "mapfit-out.csv"\n',
  );
  await page.setViewportSize({ width: 900, height: 800 });
  await page.goto('/#/map');
  await page.evaluate(() => localStorage.setItem('hoppin.locale', 'en'));
  await page.reload();
  const canvas = page.locator('.map .canvas');
  await expect(canvas.locator('> svg')).toBeVisible();
  await expect.poll(() => canvas.evaluate((el) => {
    const svg = el.querySelector('svg')!;
    // Scaled to fit, unless that would go under half size.
    return svg.viewBox.baseVal.width * 0.5 > el.clientWidth - 16 || svg.width.baseVal.value <= el.clientWidth - 16 + 1;
  })).toBe(true);
});

test('warns that float can change amounts', async ({ page }) => {
  await openWith(page, 'cast', [field('columns', '{ "金額" = "float" }')]);
  await expect(page.locator('.step-note')).toContainText('BigNumber');
});
