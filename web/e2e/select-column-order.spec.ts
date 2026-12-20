import { expect, test } from '@playwright/test';

test('reorders selected columns with buttons and dragging, and saves the order', async ({ page }) => {
  await page.goto('/#pipeline');
  await page.evaluate(() => {
    localStorage.setItem('hoppin.locale', 'en');
    localStorage.setItem('hoppin.pipeline', JSON.stringify({
      kind: 'pipeline', name: 'Order', description: null, parameters: [],
      steps: [
        { name: 'Input', type: 'data-grid', fields: [{key:'columns', value:'["id", "店舗", "amount"]'}, {key:'rows', value:'[["1", "東京", "10"]]'}] },
        { name: 'Select', type: 'select', fields: [{key:'columns', value:'["amount", "id", "店舗"]'}] },
      ],
      hops: [{from:'Input', to:'Select', when:'rows'}], layout: {},
    }));
  });
  await page.reload();
  await expect(page.locator('.status')).toHaveAttribute('data-state', 'ok');
  await page.locator('.node[data-name="Select"]').click();
  const map = page.locator('.colmap');
  await map.getByRole('button', {name:'Read columns from Input'}).click();
  const items = map.getByRole('list', {name:'Output order'}).locator('li');
  await expect(items).toHaveText([/amount/, /id/, /店舗/]);
  await map.getByRole('button', {name:'Move up: 店舗'}).click();
  await expect(items).toHaveText([/amount/, /店舗/, /id/]);
  await expect(map.getByRole('button', {name:'Move up: 店舗'})).toBeFocused();
  await items.nth(2).dragTo(items.nth(0));
  await expect(items).toHaveText([/id/, /amount/, /店舗/]);
  await expect(map.getByRole('button', {name:'Move up: id'})).toBeDisabled();
  await page.locator('.inspector').getByRole('button', {name:'Preview rows', exact:true}).click();
  await expect(page.locator('section.preview thead th').filter({hasText:/^(id|amount|店舗)/})).toHaveText([/id/, /amount/, /店舗/]);
  await page.getByRole('button', {name:'TOML', exact:true}).click();
  await expect(page.locator('pre.toml')).toContainText('columns = ["id", "amount", "店舗"]');
  await page.reload();
  await page.locator('.node[data-name="Select"]').click();
  await map.getByRole('button', {name:'Read columns from Input'}).click();
  await expect(map.getByRole('list', {name:'Output order'}).locator('li')).toHaveText([/id/, /amount/, /店舗/]);
  await map.getByLabel('Keep: amount').uncheck();
  await expect(map.getByRole('list', {name:'Output order'}).locator('li')).toHaveText([/id/, /店舗/]);
  await map.getByLabel('Keep: amount').check();
  await expect(map.getByRole('list', {name:'Output order'}).locator('li')).toHaveText([/id/, /店舗/, /amount/]);
});
