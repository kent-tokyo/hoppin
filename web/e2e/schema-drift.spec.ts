import { expect, test, type APIRequestContext } from '@playwright/test';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
async function inspect(request:APIRequestContext, csv:string,name='monthly.csv') {
  const r=await request.post(`/api/inspect?name=${name}`,{data:csv,headers:{'content-type':'text/csv'}});expect(r.ok()).toBe(true);return r.json();
}
async function upload(page:import('@playwright/test').Page,name:string,csv:string) {await page.locator('input[type=file]').setInputFiles({name,mimeType:'text/csv',buffer:Buffer.from(csv)});}
const base='code,amount,note\n001,123.45,one\n002,1000.01,two\n';
test('saved CSV metadata compares next input and becomes an enforced editor contract',async({page,request})=>{
  await page.goto('/#inspect');await page.evaluate(()=>localStorage.setItem('hoppin.locale','en'));await page.reload();await upload(page,'monthly.csv',base);
  const panel=page.getByRole('region',{name:'Input schema contract',exact:true});await panel.getByText('Save or update baseline',{exact:true}).click();await panel.getByLabel('Contract name',{exact:true}).fill('Monthly sales');await panel.getByRole('button',{name:'Save new version v1',exact:true}).click();await expect(panel.getByRole('status')).toHaveText('Monthly sales · v1 — Information');
  await page.getByRole('button',{name:'Another file',exact:true}).click();
  await upload(page,'next-month.csv','amount,code,extra\n124.45,001,x\n');
  await panel.getByRole('combobox',{name:'Saved contract',exact:true}).selectOption('Monthly sales');await panel.getByRole('button',{name:'Compare and use contract',exact:true}).click();await expect(panel.getByRole('cell',{name:'Missing column (Error)',exact:true})).toBeVisible();await expect(panel.getByRole('cell',{name:'Added column (Warning)',exact:true})).toBeVisible();await expect(panel.getByRole('cell',{name:'Column order changed (Information)',exact:true})).toBeVisible();
  await page.getByRole('button',{name:'Make a pipeline',exact:true}).click();
  const pipeline=await page.evaluate(()=>JSON.parse(localStorage.getItem('hoppin.pipeline')??'null'));expect(pipeline.fail_on_rejected).toBe(true);expect(pipeline.steps[1].type).toBe('schema-contract');expect(pipeline.steps[1].fields.find((f:{key:string})=>f.key==='columns').value).toContain('decimal(');
  const composed=await request.post('/api/pipeline/compose',{data:pipeline});expect(composed.ok()).toBe(true);const answer=await composed.json();expect(answer.problem).toBeNull();
  const original=await request.get('/api/schema-contracts/Monthly%20sales?revision=1');expect(original.ok()).toBe(true);expect((await original.json()).contract.schema.columns.map((c:{name:string})=>c.name)).toEqual(['code','amount','note']);
});
test('concurrent revisions do not overwrite a baseline and old versions remain readable',async({request})=>{
 const preview=await inspect(request,base);const contract={schema:preview.schema,optional:[],allow_extra:true,cast:true,max_length:{}};
 const save=async(n:number)=>request.post('/api/schema-contracts',{data:{name:'Concurrent',expected_revision:n,contract}});
 expect((await save(0)).ok()).toBe(true);const results=await Promise.all([save(1),save(1)]);expect(results.map(r=>r.status()).sort()).toEqual([200,409]);
 const old=await request.get('/api/schema-contracts/Concurrent?revision=1');expect((await old.json()).revision).toBe(1);expect((await (await request.get('/api/schema-contracts/Concurrent')).json()).revision).toBe(2);
});
test('Excel reports changed sheet and header and confirms a suggested header before rereading',async({page,request})=>{
 const buffer=readFileSync(resolve('../fixtures/excel/report_layout.xlsx'));
 const r=await request.post('/api/excel?name=layout.xlsx',{data:buffer});expect(r.ok()).toBe(true);const preview=await r.json();
 const baseline={...preview.schema,sheet:'Salez',sheets:['Salez'],header_row:1};
 const saved=await request.post('/api/schema-contracts',{data:{name:'Excel layout',expected_revision:0,contract:{schema:baseline,optional:[],allow_extra:true,cast:true,max_length:{}}}});expect(saved.ok()).toBe(true);
 await page.goto('/#inspect');await page.evaluate(()=>localStorage.setItem('hoppin.locale','en'));await page.reload();await page.locator('input[type=file]').setInputFiles({name:'layout.xlsx',mimeType:'application/octet-stream',buffer});
 const panel=page.getByRole('region',{name:'Input schema contract',exact:true});await panel.getByRole('combobox',{name:'Saved contract',exact:true}).selectOption('Excel layout');await panel.getByRole('button',{name:'Compare and use contract',exact:true}).click();await expect(panel.getByRole('cell',{name:'Sheet changed (Warning)',exact:true})).toBeVisible();await expect(panel.getByRole('cell',{name:'Header position or height changed (Warning)',exact:true})).toBeVisible();
 // Deliberately choose a wrong header, then use the baseline-name candidate.
 await page.locator('select').filter({has:page.locator('option[value=none]')}).selectOption('1');
 await panel.getByRole('button',{name:'Compare and use contract',exact:true}).click();
 const candidate=panel.getByRole('button',{name:`Read header at row ${preview.header_row}`,exact:true});await expect(candidate).toBeVisible();await candidate.click();
 await expect.poll(async()=>page.locator('select').filter({has:page.locator('option[value=none]')}).inputValue()).toBe(String(preview.header_row));
 // Reader controls are applied by the existing reread action; API also verifies suggestions.
 const wrong={...preview.schema,header_row:1,columns:preview.schema.columns.map((c:{name:string},i:number)=>({...c,name:`wrong_${i}`}))};
 const check=await request.post('/api/schema-contracts/Excel%20layout/check',{data:{revision:1,current:wrong,grid:preview.grid.rows.map((r:{row:number,cells:string[]})=>({row:r.row,cells:r.cells}))}});expect(check.ok()).toBe(true);expect((await check.json()).drift.header_candidates).toContain(preview.header_row);
});
for(const [locale,title,save] of [['en','Input schema contract','Save or update baseline'],['ja','入力スキーマ契約','基準を保存・更新'],['zh-Hans','输入结构契约','保存或更新基准'],['zh-Hant','輸入結構契約','儲存或更新基準'],['ko','입력 스키마 계약','기준 저장 및 갱신']]) {
 test(`schema contract remains readable at 390px in ${locale}`,async({page})=>{
  await page.setViewportSize({width:390,height:844});await page.goto('/#inspect');await page.evaluate(l=>localStorage.setItem('hoppin.locale',l),locale);await page.reload();await upload(page,`layout-${locale}.csv`,base);const panel=page.getByRole('region',{name:title,exact:true});await expect(panel).toBeVisible();await panel.getByText(save,{exact:true}).click();expect(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth)).toBe(true);
 });
}
