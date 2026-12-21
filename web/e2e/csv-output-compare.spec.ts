import { expect, test } from '@playwright/test';

test('compares CSV fields locally, including quoted newlines and missing records', async ({page}) => {
  await page.goto('/#/output-compare');
  await page.evaluate(() => localStorage.setItem('hoppin.locale', 'en'));
  await page.reload();
  const posts: string[] = [];
  page.on('request', request => { if (request.method() === 'POST') posts.push(request.url()); });
  await page.getByLabel('Comparison mode').selectOption('csv');
  const before = page.getByLabel('Before', {exact:true});
  const after = page.getByLabel('After', {exact:true});
  await before.setInputFiles({name:'before.csv', mimeType:'text/csv', buffer:Buffer.from('name,value\r\n東京,"a,b\nline"\r\n大阪,10\r\n')});
  await after.setInputFiles({name:'after.csv', mimeType:'text/csv', buffer:Buffer.from('name,value\n"東京","a,b\nline"\n大阪,20\n札幌,30\n')});
  await page.getByRole('button', {name:'Compare', exact:true}).click();
  await expect(page.getByRole('status')).toHaveText('Different items: 2. Showing 2.');
  const changed = page.getByRole('row').filter({has: page.getByRole('rowheader', {name:'2', exact:true})});
  await expect(changed.getByRole('cell', {name:'10', exact:true})).toBeVisible();
  await expect(changed.getByRole('cell', {name:'20', exact:true})).toBeVisible();
  await expect(changed).toContainText('value');
  await expect(page.getByRole('row', {name:/3 Not present Record present/})).toBeVisible();
  expect(posts).toEqual([]);
});

test('supports TSV, rejects bad CSV and clears results on mode change', async ({page}) => {
  await page.goto('/#/output-compare');
  await page.evaluate(() => localStorage.setItem('hoppin.locale', 'en'));
  await page.reload();
  await page.getByLabel('Comparison mode').selectOption('csv');
  await page.getByLabel('Separator').selectOption('\t');
  const before = page.getByLabel('Before', {exact:true});
  const after = page.getByLabel('After', {exact:true});
  await before.setInputFiles({name:'before.tsv', mimeType:'text/plain', buffer:Buffer.from('id\tvalue\n1\t"a,b"\n')});
  await after.setInputFiles({name:'after.tsv', mimeType:'text/plain', buffer:Buffer.from('id\tvalue\n1\ta,b\n')});
  await page.getByRole('button', {name:'Compare', exact:true}).click();
  await expect(page.getByRole('status')).toHaveText('No differences under these comparison rules.');
  await after.setInputFiles({name:'bad.tsv', mimeType:'text/plain', buffer:Buffer.from('id\tvalue\n1\t"broken')});
  await page.getByRole('button', {name:'Compare', exact:true}).click();
  await expect(page.getByRole('alert')).toHaveText('CSV quoting is invalid.');
  await page.getByLabel('Comparison mode').selectOption('text');
  await expect(page.getByRole('alert')).toHaveCount(0);
  await expect(page.getByRole('status')).toHaveCount(0);
});

test('matches CSV records by key and rejects duplicates', async ({page}) => {
  await page.goto('/#/output-compare');
  await page.evaluate(() => localStorage.setItem('hoppin.locale', 'en'));
  await page.reload();
  await page.getByLabel('Comparison mode').selectOption('csv');
  await page.getByLabel('Match records').selectOption('key');
  await page.getByLabel('Key column name').fill('id');
  const before = page.getByLabel('Before', {exact:true});
  const after = page.getByLabel('After', {exact:true});
  await before.setInputFiles({name:'before.csv', mimeType:'text/csv', buffer:Buffer.from('id,value\n東京,old\n大阪,same\n')});
  await after.setInputFiles({name:'after.csv', mimeType:'text/csv', buffer:Buffer.from('id,value\n大阪,same\n東京,new\n')});
  await page.getByRole('button', {name:'Compare', exact:true}).click();
  await expect(page.getByRole('status')).toHaveText('Different items: 1. Showing 1.');
  await expect(page.getByRole('row').filter({hasText:'東京'})).toContainText('old');
  await expect(page.getByRole('row').filter({hasText:'東京'})).toContainText('new');
  await after.setInputFiles({name:'duplicate.csv', mimeType:'text/csv', buffer:Buffer.from('id,value\n東京,1\n東京,2\n')});
  await page.getByRole('button', {name:'Compare', exact:true}).click();
  await expect(page.getByRole('alert')).toHaveText('Key values must be unique in each file.');
  await page.getByLabel('Match records').selectOption('order');
  await expect(page.getByRole('alert')).toHaveCount(0);
});

test('compares large CSV files on the server and reports temporary storage', async ({page}) => {
  await page.goto('/#/output-compare');
  await page.evaluate(() => localStorage.setItem('hoppin.locale', 'en'));
  await page.reload();
  await page.getByLabel('Comparison mode').selectOption('csv');
  await page.getByLabel('Match records').selectOption('key');
  await page.getByLabel('Key column name').fill('id');
  const padding = 'x'.repeat(2_100_000);
  await page.getByLabel('Before', {exact:true}).setInputFiles({name:'before.csv', mimeType:'text/csv', buffer:Buffer.from(`id,value\n1,${padding}\n2,old\n`)});
  await page.getByLabel('After', {exact:true}).setInputFiles({name:'after.csv', mimeType:'text/csv', buffer:Buffer.from(`id,value\n2,new\n1,${padding}\n`)});
  await expect(page.getByText(/temporarily stored on the Hoppin server/)).toBeVisible();
  await page.getByRole('button', {name:'Compare', exact:true}).click();
  await expect(page.getByRole('status')).toHaveText('Different items: 1. Showing 1.');
  const difference = page.getByRole('row').filter({hasText:'old'});
  await expect(difference).toContainText('new');
  await expect(difference).toContainText('2');
});

test('compares ten million rows through the server', async ({page}) => {
  const beforePath = process.env.HOPPIN_CSV_LARGE_BEFORE;
  const afterPath = process.env.HOPPIN_CSV_LARGE_AFTER;
  test.skip(!beforePath || !afterPath, 'large comparison fixtures are supplied separately');
  test.setTimeout(300_000);
  await page.goto('/#/output-compare');
  await page.evaluate(() => localStorage.setItem('hoppin.locale', 'en'));
  await page.reload();
  await page.getByLabel('Comparison mode').selectOption('csv');
  await page.getByLabel('Match records').selectOption('key');
  await page.getByLabel('Key column name').fill('id');
  await page.getByLabel('Before', {exact:true}).setInputFiles(beforePath!);
  await page.getByLabel('After', {exact:true}).setInputFiles(afterPath!);
  await page.getByRole('button', {name:'Compare', exact:true}).click();
  await expect(page.getByRole('status')).toHaveText('Different items: 3. Showing 3.', {timeout: 240_000});
  await expect(page.getByRole('row').filter({hasText:'2222222'})).toContainText('Record present');
  await expect(page.getByRole('row').filter({hasText:'5555555'})).toContainText('changed');
  await expect(page.getByRole('row').filter({hasText:'10000000'})).toContainText('Record present');
});
