import { expect,test } from '@playwright/test';
import {readFileSync} from 'node:fs';
import {resolve} from 'node:path';
const data='id,group,amount\n'+Array.from({length:2000},(_,i)=>`${i},${i<1000?'early':'late'},${i}\n`).join('');
test('whole-input random sampling can be configured and reproduced from the file UI',async({page,request})=>{
 await page.goto('/#inspect');await page.evaluate(()=>localStorage.setItem('hoppin.locale','en'));await page.reload();await page.locator('input[type=file]').setInputFiles({name:'distribution.csv',mimeType:'text/csv',buffer:Buffer.from(data)});
 const panel=page.getByRole('region',{name:'Data profiling',exact:true});await panel.getByRole('combobox',{name:'Sampling',exact:true}).selectOption('reservoir');await panel.getByRole('spinbutton',{name:'Maximum sample rows',exact:true}).fill('100');await panel.getByRole('textbox',{name:'Seed',exact:true}).fill('18446744073709551615');
 const responsePromise=page.waitForResponse(r=>r.url().includes('/api/inspect?')&&r.url().includes('profile_sampling=reservoir'));
 await panel.getByRole('button',{name:'Analyze again',exact:true}).click();const response=await responsePromise;expect(response.ok()).toBe(true);const a=await response.json();expect(a.profile.seed).toBe('18446744073709551615');expect(a.profile.sampled_rows).toBe(100);expect(a.profile.columns[2].max).toBeGreaterThan(1800);expect(a.sample.length).toBe(200);
 const again=await request.post('/api/inspect?name=distribution.csv&profile_sampling=reservoir&profile_size=100&profile_seed=18446744073709551615',{data,headers:{'content-type':'text/csv'}});expect((await again.json()).profile).toEqual(a.profile);
 await panel.getByText('Distributions and statistics',{exact:true}).click();await panel.getByRole('combobox',{name:'Column',exact:true}).selectOption('amount');await expect(panel.getByRole('img',{name:'amount: Numeric distribution',exact:true})).toBeVisible();await panel.getByText('Show interval counts',{exact:true}).click();expect(await panel.locator('.distribution tbody tr').count()).toBe(10);
 await panel.getByRole('combobox',{name:'Column',exact:true}).selectOption('group');await expect(panel.getByText('late',{exact:true})).toBeVisible();await expect(panel.getByText('early',{exact:true})).toBeVisible();
});
for (const [locale,title,distribution,column] of [['en','Data profiling','Distributions and statistics','Column'],['ja','データ分析','分布と統計','列名'],['zh-Hans','数据分析','分布与统计','列名'],['zh-Hant','資料分析','分布與統計','欄名'],['ko','데이터 분석','분포 및 통계','열']]) {
 test(`distribution charts and statistics fit 390px in ${locale}`,async({page},testInfo)=>{
 await page.setViewportSize({width:390,height:844});await page.goto('/#inspect');await page.evaluate(l=>localStorage.setItem('hoppin.locale',l),locale);await page.reload();await page.locator('input[type=file]').setInputFiles({name:'distribution.csv',mimeType:'text/csv',buffer:Buffer.from(data)});const panel=page.getByRole('region',{name:title,exact:true});await panel.getByText(distribution,{exact:true}).click();await panel.getByRole('combobox',{name:column,exact:true}).selectOption('amount');await expect(panel.locator('svg[role=img]')).toBeVisible();expect(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth)).toBe(true);if(locale==='ja')await page.screenshot({path:testInfo.outputPath('distribution.png'),fullPage:true});
 });
}

test('Excel can request a whole-sheet reservoir without changing its table preview',async({page})=>{
 await page.goto('/#inspect');await page.evaluate(()=>localStorage.setItem('hoppin.locale','en'));await page.reload();await page.locator('input[type=file]').setInputFiles({name:'report_layout.xlsx',mimeType:'application/octet-stream',buffer:readFileSync(resolve('../fixtures/excel/report_layout.xlsx'))});
 const panel=page.getByRole('region',{name:'Data profiling',exact:true});await panel.getByRole('combobox',{name:'Sampling',exact:true}).selectOption('reservoir');await panel.getByRole('spinbutton',{name:'Maximum sample rows',exact:true}).fill('2');
 const responsePromise=page.waitForResponse(r=>r.url().includes('/api/excel?')&&r.url().includes('profile_sampling=reservoir'));await panel.getByRole('button',{name:'Analyze again',exact:true}).click();const response=await responsePromise;expect(response.ok()).toBe(true);const result=await response.json();expect(result.profile.sampled_rows).toBe(2);expect(result.profile.rows_seen).toBe(result.rows);expect(result.sample.length).toBeGreaterThan(2);await expect(panel.getByText('Analyzed 2 of 4 rows',{exact:true})).toBeVisible();
});
