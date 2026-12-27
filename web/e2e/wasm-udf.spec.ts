import {expect,test,type APIRequestContext,type Page} from '@playwright/test';
import {readFileSync,writeFileSync} from 'node:fs';import {resolve} from 'node:path';import {createHash} from 'node:crypto';
const bytes=readFileSync(resolve('../fixtures/reliability/echo-udf.wasm'));const digest=createHash('sha256').update(bytes).digest('hex');
const step=(name:string,type:string,fields:Record<string,string>)=>({name,type,fields:Object.entries(fields).map(([key,value])=>({key,value}))});
function pipeline(name='Sandbox rows') {return {kind:'pipeline',name,description:null,parameters:[],fail_on_rejected:true,steps:[step('Input','data-grid',{columns:'["id"]',rows:'[["001"],["002"],["日本語"]]'}),step('Wasm','external-udf',{transport:'"wasm"',module:'"echo-udf.wasm"','module-sha256':JSON.stringify(digest),columns:'["id"]',outputs:'{copied="string"}','batch-size':'2',fuel:'1000000',memory:'"16 MiB"'}),step('Out','csv-output',{file:JSON.stringify(`${name}.csv`)})],hops:[],layout:{Input:[40,40],Wasm:[280,40],Out:[530,40]}};}
function seed(){writeFileSync(resolve('e2e/.work/echo-udf.wasm'),bytes);}
async function open(page:Page,p:unknown,locale='en'){await page.goto('/#pipeline');await page.evaluate(({p,locale})=>{localStorage.setItem('hoppin.locale',locale);localStorage.setItem('hoppin.pipeline',JSON.stringify(p));},{p,locale});await page.reload();await expect(page.locator('.status')).toHaveAttribute('data-state','ok');}
async function start(request:APIRequestContext,p:unknown){const response=await request.post('/api/pipeline/run',{data:{pipeline:p}});expect(response.ok()).toBe(true);return (await response.json()).id as number;}
async function done(request:APIRequestContext,id:number){await expect.poll(async()=> (await(await request.get(`/api/pipeline/run/${id}`)).json()).done).toBe(true);return (await(await request.get(`/api/pipeline/run/${id}`)).json()).answer;}
test('pure pinned WASM previews ordered rows and runs with fail-on-rejected enabled',async({page,request})=>{
 seed();const p=pipeline();await open(page,p);await page.locator('.node[data-name="Wasm"]').click();await page.locator('.inspector').getByRole('button',{name:'Preview rows',exact:true}).click();const preview=page.locator('section.preview');await expect(preview.locator('tbody tr')).toHaveCount(3);await expect(preview.getByRole('cell',{name:'001',exact:true})).toHaveCount(2);await expect(preview.getByRole('cell',{name:'日本語',exact:true})).toHaveCount(2);
 const answer=await done(request,await start(request,p));expect(answer.problem).toBeNull();expect(answer.written).toBe(3);const result=readFileSync(resolve('e2e/.work/Sandbox rows.csv'),'utf8');expect(result).toContain('001,001');expect(result).toContain('日本語,日本語');
});
test('checksum failure preserves an existing output',async({request})=>{
 seed();const p=pipeline('Wasm pin failure');p.steps[1].fields.find(f=>f.key==='module-sha256')!.value=JSON.stringify('0'.repeat(64));writeFileSync(resolve('e2e/.work/Wasm pin failure.csv'),'existing');const result=await done(request,await start(request,p));expect(result.problem.message).toContain('checksum');expect(readFileSync(resolve('e2e/.work/Wasm pin failure.csv'),'utf8')).toBe('existing');

});
test('pure WASM output can enter a durable quality hold and resume',async({request})=>{
 seed();const p=pipeline('Wasm quality hold');p.steps.splice(2,0,step('Gate','quality-gate',{rules:'[{name="volume",metric="row-count",max="2",action="hold"}]'}));const id=await start(request,p);const held=await done(request,id);expect(held.state).toBe('awaiting-review');const response=await request.post(`/api/quality-reviews/${id}`,{data:{decision:'approve',reason:'Three echo rows are expected.'}});expect(response.ok()).toBe(true);const result=await done(request,(await response.json()).id);expect(result.problem).toBeNull();expect(result.written).toBe(3);
});
for(const [locale,moduleLabel,fuelLabel,choice] of [['en','Local WASM module file','WASM execution fuel budget','WASM sandbox'],['ja','ローカルのWASMモジュール','WASMの実行量上限（fuel）','WASMサンドボックス'],['zh-Hans','本地WASM模块文件','WASM执行量上限（fuel）','WASM沙箱'],['zh-Hant','本機WASM模組檔案','WASM執行量上限（fuel）','WASM沙箱'],['ko','로컬 WASM 모듈 파일','WASM 실행량 한도 (fuel)','WASM 샌드박스']]){
 test(`WASM settings have localized bounded inputs at 390px in ${locale}`,async({page},testInfo)=>{
  seed();await page.setViewportSize({width:390,height:844});await open(page,pipeline(),locale);await page.locator('.node[data-name="Wasm"]').click();const inspector=page.locator('.inspector');await expect(inspector.getByLabel(`${moduleLabel} module`,{exact:true})).toHaveValue('echo-udf.wasm');await expect(inspector.getByLabel(`${fuelLabel} fuel`,{exact:true})).toHaveAttribute('type','number');await expect(inspector.locator('option:checked').filter({hasText:choice})).toHaveCount(1);expect(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth)).toBe(true);if(locale==='ja')await page.screenshot({path:testInfo.outputPath('hoppin-wasm-mobile-ja.png'),fullPage:true});
 });
}
