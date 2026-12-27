import {expect,test,type APIRequestContext} from '@playwright/test';
import {createHash} from 'node:crypto';
import {readFileSync,writeFileSync,chmodSync} from 'node:fs';
import {resolve} from 'node:path';
const query=(reference:string,version:string)=>new URLSearchParams({reference,version}).toString();
async function upload(request:APIRequestContext,name:string,version:string,csv='id,amount\n001,12.30\n002,9.00\n'){
 return request.post(`/api/reference-data/import?${query(name,version)}&name=products.csv&header=yes`,{data:Buffer.from(csv)});
}
async function run(request:APIRequestContext,reference:Record<string,unknown>,name:string){
 const fields=Object.entries({file:reference.file,reference:reference.reference,version:reference.version,sha256:reference.sha256,columns:reference.columns}).map(([key,value])=>({key,value:Array.isArray(value)?`[${value.map(c=>`{name=${JSON.stringify(c.name)},type=${JSON.stringify(c.type)}}`).join(',')}]`:JSON.stringify(value)}));
 const p={kind:'pipeline',name,parameters:[],steps:[{name:'master',type:'reference-input',fields},{name:'out',type:'csv-output',fields:[{key:'file',value:JSON.stringify(`${name}.csv`)}]}],hops:[]};
 const r=await request.post('/api/pipeline/run',{data:{pipeline:p}});expect(r.ok()).toBe(true);const id=(await r.json()).id;
 await expect.poll(async()=> (await (await request.get(`/api/pipeline/run/${id}`)).json()).done).toBe(true);
 return {id,answer:(await (await request.get(`/api/pipeline/run/${id}`)).json()).answer,pipeline:p};
}
test('catalog UI imports immutable CSV, pins a typed definition, and downloads exact bytes',async({page,request})=>{
 await page.goto('/#/reference-data');await page.evaluate(()=>localStorage.setItem('hoppin.locale','en'));await page.reload();await page.getByText('Import a version',{exact:true}).click();
 await page.getByLabel('Reference name',{exact:true}).fill('UI catalog');await page.getByLabel('Version',{exact:true}).fill('v1');await page.getByLabel('Header: CSV auto/yes/none; Excel auto/none/row',{exact:true}).fill('yes');await page.locator('input[type=file]').setInputFiles({name:'products.csv',mimeType:'text/csv',buffer:Buffer.from('id,amount\n001,12.30\n002,\n')});await page.getByRole('button',{name:'Save immutable version',exact:true}).click();
 await expect(page.getByRole('heading',{name:'UI catalog · v1',exact:true})).toBeVisible();await expect(page.getByRole('cell',{name:'001',exact:true})).toBeVisible();await page.getByRole('button',{name:'Use pinned version in pipeline',exact:true}).click();
 const p=await page.evaluate(()=>JSON.parse(localStorage.getItem('hoppin.pipeline')??'null'));expect(p.steps[0].type).toBe('reference-input');const fields=Object.fromEntries(p.steps[0].fields.map((f:{key:string,value:string})=>[f.key,f.value]));expect(fields.sha256).toMatch(/^"[a-f0-9]{64}"$/);expect(fields.columns).toContain('string');
 const v=await (await request.get(`/api/reference-data/version?${query('UI catalog','v1')}`)).json();const download=await request.get(`/api/reference-data/download?${query('UI catalog','v1')}`);expect(download.ok()).toBe(true);expect(createHash('sha256').update(await download.body()).digest('hex')).toBe(v.sha256);
 const result=await run(request,v,'reference-ui-run');expect(result.answer.problem).toBeNull();expect(result.answer.references).toHaveLength(1);expect(result.answer.references[0]).toMatchObject({reference:'UI catalog',version:'v1',sha256:v.sha256,complete:true,verified:true,rows:2});
 // Opening the saved history entry also opens the original runtime provenance disclosure.
 await page.evaluate(p=>localStorage.setItem('hoppin.pipeline',JSON.stringify(p)),result.pipeline);await page.reload();await page.getByRole('button',{name:'History',exact:true}).click();const row=page.getByRole('row').filter({hasText:'reference-ui-run'}).first();await row.getByRole('button',{name:'Open',exact:true}).click();
 await page.getByRole('dialog').getByRole('button',{name:'Discard and continue',exact:true}).click();await expect(page.getByText('Reference versions used (1)',{exact:true})).toBeVisible();await page.getByText('Reference versions used (1)',{exact:true}).click();await expect(page.getByText('UI catalog · v1',{exact:true})).toBeVisible();
});
test('same identity is idempotent, changed content conflicts, new versions retain old reads',async({request})=>{
 const first=await upload(request,'Immutable','v1');expect(first.ok()).toBe(true);const v=await first.json();const same=await upload(request,'Immutable','v1');expect((await same.json()).created_at).toBe(v.created_at);
 expect((await upload(request,'Immutable','v1','id,amount\n001,999\n')).status()).toBe(409);expect((await upload(request,'Immutable','v2','id,amount\n001,999\n')).ok()).toBe(true);
 const old=await (await request.get(`/api/reference-data/preview?${query('Immutable','v1')}`)).json();expect(old.sample[0]).toEqual(['001','12.30']);expect(old.version.sha256).toBe(v.sha256);
 const concurrent=await Promise.all([upload(request,'Concurrent reference','v1','id\n1\n'),upload(request,'Concurrent reference','v1','id\n2\n')]);expect(concurrent.map(r=>r.status()).sort()).toEqual([200,409]);
});
test('typed snapshot reimport and Excel import retain declared schema; corruption fails without a version',async({request})=>{
 const first=await upload(request,'Portable','v1');const v=await first.json();const bytes=await (await request.get(`/api/reference-data/download?${query('Portable','v1')}`)).body();const copied=await request.post(`/api/reference-data/import?${query('Portable','v1')}&name=copy.hoppin-ref`,{data:bytes});expect((await copied.json()).sha256).toBe(v.sha256);
 const bad=await request.post(`/api/reference-data/import?${query('Portable','broken')}&name=copy.hoppin-ref`,{data:bytes.subarray(0,bytes.length-10)});expect(bad.status()).toBe(400);expect((await request.get(`/api/reference-data/version?${query('Portable','broken')}`)).status()).toBe(404);
 const excel=await request.post(`/api/reference-data/import?${query('Workbook catalog','v1')}&name=layout.xlsx`,{data:readFileSync(resolve('../fixtures/excel/report_layout.xlsx'))});expect(excel.ok()).toBe(true);expect((await excel.json()).rows).toBeGreaterThan(0);
});
test('modified pinned bytes fail before publication',async({request})=>{
 const v=await (await upload(request,'Tamper check','v1')).json();chmodSync(resolve('e2e/.work',v.file),0o600);writeFileSync(resolve('e2e/.work',v.file),'modified');const r=await run(request,v,'reference-corruption');expect(r.answer.problem.message).toContain('checksum');expect(r.answer.written).toBe(0);
});
for(const [locale,title,importTitle] of [['en','Reference data','Import a version'],['ja','参照データ','版を取り込む'],['zh-Hans','参照数据','导入版本'],['zh-Hant','參照資料','匯入版本'],['ko','참조 데이터','버전 가져오기']]){
 test(`reference catalog is readable at 390px in ${locale}`,async({page,request},testInfo)=>{
  await upload(request,`Mobile ${locale}`,'v1');await page.setViewportSize({width:390,height:844});await page.goto('/#/reference-data');await page.evaluate(l=>localStorage.setItem('hoppin.locale',l),locale);await page.reload();await expect(page.getByRole('heading',{name:title,exact:true})).toBeVisible();await page.getByText(importTitle,{exact:true}).click();await page.getByRole('button',{name:`Mobile ${locale}`,exact:true}).click();await expect(page.getByRole('cell',{name:'001',exact:true})).toBeVisible();expect(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),JSON.stringify(await page.locator("body *").evaluateAll(els=>els.map(e=>({tag:e.tagName,cl:e.className,x:e.getBoundingClientRect().x,w:e.getBoundingClientRect().width})).filter(v=>v.x+v.w>innerWidth+1)))).toBe(true);if(locale==='ja')await page.screenshot({path:testInfo.outputPath('hoppin-reference-mobile-ja.png'),fullPage:true});
 });
}
