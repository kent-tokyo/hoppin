import { expect, test } from '@playwright/test';

test('suggests unambiguous target names without overwriting manual mappings', async ({ page }) => {
  await page.goto('/#pipeline');
  await page.evaluate(() => {
    localStorage.setItem('hoppin.locale', 'en');
    localStorage.setItem('hoppin.pipeline', JSON.stringify({
      kind:'pipeline', name:'Mapping', description:null, parameters:[],
      steps:[
        {name:'Input', type:'data-grid', fields:[{key:'columns', value:'["id", "店舗", "code"]'}, {key:'rows', value:'[["1", "東京", "A"]]'}]},
        {name:'Rename', type:'rename', fields:[{key:'columns', value:'{ "店舗" = "shop" }'}]},
        {name:'Output', type:'csv-output', fields:[{key:'file', value:'"out.csv"'}]},
      ],
      hops:[{from:'Input',to:'Rename',when:'rows'},{from:'Rename',to:'Output',when:'rows'}], layout:{},
    }));
  });
  await page.reload();
  await expect(page.locator('.status')).toHaveAttribute('data-state', 'ok');
  await page.locator('.node[data-name="Rename"]').click();
  const map = page.locator('.colmap');
  await map.getByRole('button', {name:'Read columns from Input'}).click();
  await expect(map.getByLabel('New name: 店舗')).toHaveValue('shop');
  await map.locator('summary').click();
  await map.getByLabel('Target column names, one per line').fill('ID\n店舗\nＣＯＤＥ');
  await map.getByRole('button', {name:'Suggest matches'}).click();
  await expect(map.getByRole('status')).toHaveText('Added 2 mapping(s).');
  await expect(map.getByLabel('New name: id')).toHaveValue('ID');
  await expect(map.getByLabel('New name: 店舗')).toHaveValue('shop');
  await expect(map.getByLabel('New name: code')).toHaveValue('ＣＯＤＥ');
  await map.getByLabel('New name: code').fill('ITEM_CODE');
  await map.getByLabel('New name: code').press('Enter');
  await page.getByRole('button', {name:'TOML', exact:true}).click();
  await expect(page.locator('pre.toml')).toContainText('code = "ITEM_CODE"');
  await expect(page.locator('pre.toml')).toContainText('"店舗" = "shop"');
});
