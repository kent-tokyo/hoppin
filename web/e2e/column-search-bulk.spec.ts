import { expect, test } from '@playwright/test';

test('searches and bulk edits visible columns while retaining other selections and order', async ({ page }) => {
  await page.goto('/#pipeline');
  await page.evaluate(() => {
    localStorage.setItem('hoppin.locale', 'en');
    localStorage.setItem('hoppin.pipeline', JSON.stringify({
      kind:'pipeline', name:'Columns', description:null, parameters:[],
      steps:[
        {name:'Input', type:'data-grid', fields:[{key:'columns', value:'["id", "店舗名", "店舗コード", "amount"]'}, {key:'rows', value:'[["1", "東京", "A", "10"]]'}]},
        {name:'Select', type:'select', fields:[{key:'columns', value:'["amount", "id"]'}]},
      ],
      hops:[{from:'Input',to:'Select',when:'rows'}], layout:{},
    }));
  });
  await page.reload();
  await expect(page.locator('.status')).toHaveAttribute('data-state', 'ok');
  await page.locator('.node[data-name="Select"]').click();
  const map = page.locator('.colmap');
  await map.getByRole('button', {name:'Read columns from Input'}).click();
  await map.getByLabel('Search input columns').fill('店舗');
  await expect(map.getByLabel('Keep: 店舗名')).toBeVisible();
  await expect(map.getByLabel('Keep: id')).toHaveCount(0);
  await map.getByRole('button', {name:'Select visible'}).click();
  const selected = map.getByRole('list', {name:'Output order'}).locator('li');
  await expect(selected).toHaveText([/amount/, /id/, /店舗名/, /店舗コード/]);
  await map.getByRole('button', {name:'Clear visible'}).click();
  await expect(selected).toHaveText([/amount/, /id/]);
  await map.getByLabel('Search input columns').fill('ＩＤ');
  await expect(map.getByLabel('Keep: id')).toBeChecked();
  await map.getByLabel('Search input columns').fill('not-found');
  await expect(map.getByRole('status')).toHaveText('No matching input columns.');
  await expect(map.getByRole('button', {name:'Clear visible'})).toBeDisabled();
  await page.getByRole('button', {name:'TOML', exact:true}).click();
  await expect(page.locator('pre.toml')).toContainText('columns = ["amount", "id"]');
});

test('bulk selection in a remove step changes only matching input columns', async ({ page }) => {
  await page.goto('/#pipeline');
  await page.evaluate(() => {
    localStorage.setItem('hoppin.locale', 'en');
    localStorage.setItem('hoppin.pipeline', JSON.stringify({
      kind:'pipeline', name:'Remove columns', description:null, parameters:[],
      steps:[
        {name:'Input', type:'data-grid', fields:[{key:'columns', value:'["id", "店舗名", "amount"]'}, {key:'rows', value:'[["1", "東京", "10"]]'}]},
        {name:'Remove', type:'remove', fields:[{key:'columns', value:'["amount"]'}]},
      ],
      hops:[{from:'Input',to:'Remove',when:'rows'}], layout:{},
    }));
  });
  await page.reload();
  await expect(page.locator('.status')).toHaveAttribute('data-state', 'ok');
  await page.locator('.node[data-name="Remove"]').click();
  const map = page.locator('.colmap');
  await map.getByRole('button', {name:'Read columns from Input'}).click();
  await map.getByLabel('Search input columns').fill('id');
  await map.getByRole('button', {name:'Select visible'}).click();
  await expect(map.getByLabel('Drop: id')).toBeChecked();
  await map.getByLabel('Search input columns').clear();
  await expect(map.getByLabel('Drop: amount')).toBeChecked();
  await expect(map.getByLabel('Drop: 店舗名')).not.toBeChecked();
  await page.getByRole('button', {name:'TOML', exact:true}).click();
  await expect(page.locator('pre.toml')).toContainText('columns = ["amount", "id"]');
});
