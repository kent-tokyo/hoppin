import { expect, test } from '@playwright/test';

const CSV = '店舗,商品,金額\n東京,りんご,1200\n大阪,ﾐｶﾝ,800\n東京,ぶどう,3000\n札幌,りんご,500\n,バナナ,\n';

async function inspect(page: import('@playwright/test').Page) {
  await page.goto('/#inspect');
  await page.evaluate(() => localStorage.setItem('hoppin.locale', 'en'));
  await page.reload();
  await page.locator('input[type=file]').setInputFiles({
    name: 'sales.csv',
    mimeType: 'text/csv',
    buffer: Buffer.from(CSV),
  });
  const table = page.locator('section.table-panel table.data');
  await expect(table.locator('tbody tr')).toHaveCount(5);
  return table;
}

const column = (table: import('@playwright/test').Locator, n: number) =>
  table.locator(`tbody tr td:nth-child(${n + 2})`).allInnerTexts();

test('clicking a column header sorts the rows shown, numbers by value', async ({ page }) => {
  const table = await inspect(page);
  const amount = table.locator('thead th', { hasText: '金額' });

  await amount.locator('button.sort').click();
  await expect(amount).toHaveAttribute('aria-sort', 'ascending');
  expect(await column(table, 2)).toEqual(['500', '800', '1200', '3000', '']);
  // The line numbers stay those of the file.
  expect(await table.locator('tbody td.ln').allInnerTexts()).toEqual(['5', '3', '2', '4', '6']);

  await amount.locator('button.sort').click();
  await expect(amount).toHaveAttribute('aria-sort', 'descending');
  expect(await column(table, 2)).toEqual(['3000', '1200', '800', '500', '']);

  await amount.locator('button.sort').click();
  await expect(amount).toHaveAttribute('aria-sort', 'none');
  expect(await column(table, 2)).toEqual(['1200', '800', '3000', '500', '']);
});

test('columns can be filtered by text and by number', async ({ page }) => {
  const table = await inspect(page);
  const panel = page.locator('section.table-panel');
  await panel.locator('button', { hasText: 'Filter' }).click();

  await table.locator('tr.filters input[data-col="0"]').fill('東京');
  await expect(table.locator('tbody tr')).toHaveCount(2);
  await expect(panel.locator('.count')).toHaveText('2 of 5 shown match');

  await table.locator('tr.filters input[data-col="2"]').fill('>2000');
  expect(await column(table, 1)).toEqual(['ぶどう']);

  await table.locator('tr.filters input[data-col="0"]').fill('');
  await table.locator('tr.filters input[data-col="2"]').fill('');
  // Half-width katakana is found by its full-width spelling.
  await table.locator('tr.filters input[data-col="1"]').fill('ミカン');
  expect(await column(table, 0)).toEqual(['大阪']);

  await table.locator('tr.filters input[data-col="1"]').fill('メロン');
  await expect(panel).toContainText('No rows match the filters');

  await panel.locator('button', { hasText: 'Clear filters' }).click();
  await expect(table.locator('tbody tr')).toHaveCount(5);
});
