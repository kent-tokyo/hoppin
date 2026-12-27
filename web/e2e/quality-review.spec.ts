import { expect, test, type APIRequestContext } from '@playwright/test';
import { writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
const step = (name:string,type:string,fields:Record<string,string>) => ({name,type,fields:Object.entries(fields).map(([key,value])=>({key,value}))});
function pipeline(name:string, file?:string) {
  return {name,kind:'pipeline',parameters:[],steps:[
    file ? step('input','csv-input',{file:JSON.stringify(file)}) : step('input','data-grid',{columns:'["id"]',rows:'[["A"],["B"]]'}),
    step('gate','quality-gate',{rules:'[{name="volume",metric="row-count",max="1",action="hold"}]'}),
    step('output','csv-output',{file:JSON.stringify(`${name}.csv`)}),
  ],hops:[]};
}
async function start(request:APIRequestContext, p:ReturnType<typeof pipeline>) {
  const result=await request.post('/api/pipeline/run',{data:{pipeline:p}});expect(result.ok()).toBe(true);return (await result.json()).id as number;
}
async function done(request:APIRequestContext,id:number) {
  await expect.poll(async()=> (await (await request.get(`/api/pipeline/run/${id}`)).json()).done).toBe(true);
  return (await (await request.get(`/api/pipeline/run/${id}`)).json()).answer;
}
async function record(request:APIRequestContext,id:number) {return (await (await request.get('/api/quality-reviews')).json()).find((r:{run_id:number})=>r.run_id===id);}

test('a persisted hold can be reviewed and resumed once through the UI',async({page,request})=>{
  const name='quality-ui-resume';const id=await start(request,pipeline(name));const held=await done(request,id);expect(held.state).toBe('awaiting-review');expect(held.written).toBe(0);
  await page.goto('/#/approvals');await page.evaluate(()=>localStorage.setItem('hoppin.locale','en'));await page.reload();
  const card=page.getByRole('article',{name:`${name} #${id}`,exact:true});await expect(card.getByText('2',{exact:true}).last()).toBeVisible();await card.getByLabel('Decision reason').fill('Two rows are expected for this test.');
  await card.getByRole('button',{name:'Approve and resume',exact:true}).click();
  await expect.poll(async()=> (await record(request,id))?.resumed_run).toBeTruthy();const next=(await record(request,id)).resumed_run;const result=await done(request,next);expect(result.problem).toBeNull();expect(result.written).toBe(2);await expect.poll(async()=> (await record(request,id)).status).toBe('finished');
  const repeat=await request.post(`/api/quality-reviews/${id}`,{data:{decision:'approve',reason:'Duplicate delivery'}});expect(repeat.ok()).toBe(true);expect((await repeat.json()).id).toBe(next);
  const conflict=await request.post(`/api/quality-reviews/${id}`,{data:{decision:'reject',reason:'Too late'}});expect(conflict.status()).toBe(409);
  const history=await (await request.get('/api/pipeline/runs')).json();expect(history.runs.filter((r:{again_of:number})=>r.again_of===id)).toHaveLength(1);
});

test('changed input with the same metric requires a new approval',async({request})=>{
  const file='quality-changing-source.csv';writeFileSync(resolve('e2e/.work',file),'id\nA\nB\n');const id=await start(request,pipeline('quality-change',file));const old=await done(request,id);
  writeFileSync(resolve('e2e/.work',file),'id\nC\nD\n');const response=await request.post(`/api/quality-reviews/${id}`,{data:{decision:'approve',reason:'Approve original observed input'}});expect(response.ok()).toBe(true);const next=(await response.json()).id;
  const changed=await done(request,next);expect(changed.state).toBe('awaiting-review');expect(changed.written).toBe(0);expect(changed.quality_review.requests[0].proof.digest).not.toBe(old.quality_review.requests[0].proof.digest);expect(changed.quality_review.requests[0].rules[0].value).toBe('2');
});

test('rejecting a quality exception never starts another load',async({request})=>{
  const id=await start(request,pipeline('quality-reject'));await done(request,id);const response=await request.post(`/api/quality-reviews/${id}`,{data:{decision:'reject',reason:'Volume needs correction'}});expect(response.ok()).toBe(true);expect((await record(request,id)).status).toBe('rejected');
  const approve=await request.post(`/api/quality-reviews/${id}`,{data:{decision:'approve',reason:'Conflicting decision'}});expect(approve.status()).toBe(409);expect((await record(request,id)).resumed_run).toBeNull();
});

for (const [locale,title,approve] of [
  ['en','Quality exception reviews','Approve and resume'],['ja','品質例外の承認','承認して再開'],['zh-Hans','质量例外审批','批准并恢复'],['zh-Hant','品質例外審核','核准並恢復'],['ko','품질 예외 승인','승인 후 재개'],
]) {
  test(`quality decisions are readable at 390px in ${locale}`,async({page,request})=>{
    const name=`quality-layout-${locale}`;const id=await start(request,pipeline(name));await done(request,id);await page.setViewportSize({width:390,height:844});await page.goto('/#/approvals');await page.evaluate(l=>localStorage.setItem('hoppin.locale',l),locale);await page.reload();
    const section=page.getByRole('region',{name:title,exact:true});const card=section.getByRole('article',{name:`${name} #${id}`,exact:true});await expect(card.getByRole('button',{name:approve,exact:true})).toBeVisible();expect(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth)).toBe(true);
  });
}

test('resume can re-enter original parameter values without storing them',async({page,request})=>{
  const name='quality-parameters';const p=pipeline(name);p.steps[1].fields[0].value=p.steps[1].fields[0].value.replace('max="1"','max="${VOLUME_LIMIT}"');
  const response=await request.post('/api/pipeline/run',{data:{pipeline:p,secrets:[['VOLUME_LIMIT','1']]}});expect(response.ok()).toBe(true);const id=(await response.json()).id;expect((await done(request,id)).state).toBe('awaiting-review');expect((await record(request,id)).parameters).toContain('VOLUME_LIMIT');
  await page.goto('/#/approvals');await page.evaluate(()=>localStorage.setItem('hoppin.locale','en'));await page.reload();const card=page.getByRole('article',{name:`${name} #${id}`,exact:true});await card.getByLabel('Parameter: VOLUME_LIMIT',{exact:true}).fill('1');await card.getByLabel('Decision reason').fill('Original parameter confirmed');await card.getByRole('button',{name:'Approve and resume',exact:true}).click();await expect.poll(async()=> (await record(request,id)).resumed_run).toBeTruthy();expect((await done(request,(await record(request,id)).resumed_run)).problem).toBeNull();
});

test('the editor presents a quality hold as waiting, with a review action',async({page})=>{
  const p={...pipeline('quality-editor-wait'),description:null,layout:{input:[40,40],gate:[240,40],output:[440,40]}};
  await page.goto('/#pipeline');await page.evaluate(p=>{localStorage.setItem('hoppin.locale','en');localStorage.setItem('hoppin.pipeline',JSON.stringify(p));},p);await page.reload();await expect(page.locator('.status')).toHaveAttribute('data-state','ok');await page.locator('.toolbar').getByRole('button',{name:'Run',exact:true}).click();await page.getByRole('dialog').getByRole('button',{name:'Run',exact:true}).click();
  const banner=page.locator('.banner.neutral');await expect(banner.getByText('Awaiting quality review',{exact:true})).toBeVisible();await expect(banner.getByRole('link',{name:'Review quality exceptions'})).toHaveAttribute('href','#/approvals');await expect(page.locator('.banner.bad')).toHaveCount(0);
});
