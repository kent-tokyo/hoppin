import { expect, test } from '@playwright/test';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

for (const [locale, title, key] of [
  ['en', 'Data profiling', 'Primary key candidate'],
  ['ja', 'データ分析', '主キー候補'],
  ['zh-Hans', '数据分析', '主键候选'],
  ['zh-Hant', '資料分析', '主鍵候選'],
  ['ko', '데이터 분석', '기본 키 후보'],
]) {
  test(`CSV profiling in ${locale} on a narrow screen`, async ({ page }, testInfo) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto('/#inspect');
    await page.evaluate((l) => localStorage.setItem('hoppin.locale', l), locale);
    await page.reload();
    await page.locator('input[type=file]').setInputFiles({ name: 'profile.csv', mimeType: 'text/csv',
      buffer: Buffer.from('id,name,amount\n001, ＡＢＣ ,1\n002,ABC,2\n003,x,3\n004,x,oops\n005,x,1000\n') });
    const profile = page.getByRole('region', { name: title, exact: true });
    await expect(profile.getByRole('heading', { name: title, exact: true })).toBeVisible();
    await expect(profile.getByText(key, { exact: true }).first()).toBeVisible();
    await expect(profile.locator('table.summary tbody tr')).toHaveCount(3);
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
    if (locale === "ja") await page.screenshot({ path: testInfo.outputPath("profile.png"), fullPage: true, animations: "disabled" });
  });
}

test('large preview labels profiling as a sample and preserves the API counts', async ({ request }) => {
  const csv = 'id,value\n' + Array.from({ length: 1001 }, (_, i) => `${i},x\n`).join('');
  const response = await request.post('/api/inspect?name=profile.csv', { data: csv, headers: { 'content-type': 'text/csv' } });
  expect(response.ok()).toBe(true);
  const data = await response.json();
  expect(data.profile.rows_seen).toBe(1001);
  expect(data.profile.sampled_rows).toBeLessThan(1001);
  expect(data.profile.complete).toBe(false);
  expect(data.rows).toBe(1001);
});


test('Excel preview displays its profile and API sample scope', async ({ page, request }) => {
  const buffer = readFileSync(resolve('../fixtures/excel/report_layout.xlsx'));
  const response = await request.post('/api/excel?name=report_layout.xlsx', {data: buffer, headers: {'content-type':'application/octet-stream'}});
  expect(response.ok()).toBe(true);
  const data = await response.json();
  expect(data.profile.columns.length).toBe(data.headers.length);
  expect(data.profile.sampled_rows).toBe(data.sample.length);
  await page.setViewportSize({width:390,height:844});
  await page.goto('/#inspect');
  await page.evaluate(() => localStorage.setItem('hoppin.locale', 'ja'));await page.reload();
  await page.locator('input[type=file]').setInputFiles({name:'report_layout.xlsx',mimeType:'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet',buffer});
  const profile = page.getByRole('region',{name:'データ分析',exact:true});
  await expect(profile).toBeVisible();
  await expect(profile.locator('table.summary tbody tr')).toHaveCount(data.headers.length);
});
