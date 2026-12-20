import { expect, test } from '@playwright/test';

const types = [
  {type:'filter', kind:'pipeline', role:'transform', keys:[]},
  {type:'csv-input', kind:'pipeline', role:'input', keys:[]},
  {type:'join', kind:'pipeline', role:'transform', keys:[]},
  {type:'join', kind:'workflow', role:'action', keys:[]},
];

async function openEditor(page: import('@playwright/test').Page, kind: 'pipeline' | 'workflow') {
  await page.route('**/api/pipeline/steps', route => route.fulfill({json:types}));
  await page.goto('/#pipeline');
  await page.evaluate((k) => {
    localStorage.setItem('hoppin.locale', 'en');
    localStorage.setItem('hoppin.pipeline', JSON.stringify({kind:k, name:'', description:null, parameters:[], steps:[], hops:[], layout:{}}));
  }, kind);
  await page.reload();
}

test('finds pipeline steps in other languages without switching UI language', async ({page}) => {
  await openEditor(page, 'pipeline');
  const search = page.getByRole('searchbox', {name:'Find a step in any supported language'});
  const palette = page.getByRole('navigation', {name:'Steps'});
  for (const term of ['絞り込み', '筛选', '篩選', '필터', 'FILTER']) {
    await search.fill(term);
    await expect(palette.getByRole('button', {name:'Filter rows'})).toBeVisible();
  }
  await search.fill('ＣＳＶ 输入');
  await expect(palette.getByRole('button', {name:'CSV input'})).toBeVisible();
  await expect(palette.getByRole('button', {name:'Filter rows'})).toHaveCount(0);
  await search.fill('no-such-step');
  await expect(palette.getByRole('button', {name:'CSV input'})).toHaveCount(0);
});

test('uses workflow action labels for a name shared with pipeline steps', async ({page}) => {
  await openEditor(page, 'workflow');
  const search = page.getByRole('searchbox', {name:'Find a step in any supported language'});
  const palette = page.locator('nav.palette');
  await search.fill('分岐 待つ');
  await expect(palette.getByRole('button', {name:'Wait for branches'})).toBeVisible();
  await search.fill('結合');
  await expect(palette.getByRole('button', {name:'Wait for branches'})).toHaveCount(0);
});
