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
