import { expect, test } from '@playwright/test';

test('validates the edited snapshot before replay and displays progress', async ({ page }) => {
  let submitted: unknown;
  await page.route('**/api/recovery/sessions**', async route => {
    const req = route.request(); const url = new URL(req.url());
    if (url.pathname.endsWith('/sessions') && req.method() === 'POST') return route.fulfill({json:{id:'session', total:1}});
    if (url.pathname.endsWith('/validate')) {
      submitted = req.postDataJSON();
      return route.fulfill({json:{stage_id:'verified', valid:1, errors:[], preview:[{id:1,fields:[{name:'id',type:'Integer',value:'2'}]}], preview_truncated:false}});
    }
    if (url.pathname.endsWith('/execute')) {
      expect(req.postDataJSON()).toEqual({stage_id:'verified'});
      return route.fulfill({json:{accepted:true}});
    }
    if (url.pathname.endsWith('/status')) return route.fulfill({json:{job:{running:false,total:1,processed:1,succeeded:1,failed:0,error:null,errors:[]}}});
    if (req.method() === 'DELETE') return route.fulfill({status:204});
    return route.fulfill({json:{items:[{id:1,step:'cast',reason:'invalid integer',fields:[{name:'id',type:'String',value:'bad'}]}],next_after:1,total:1}});
  });
  await page.goto('/#/recovery');
  await page.getByLabel('Run directory').fill('/run');
  await page.getByLabel('Pipeline path').fill('/pipeline.toml');
  await page.getByRole('button', {name:'Open', exact:true}).click();
  await page.getByLabel('id (String)').fill('2');
  await page.getByRole('button', {name:'Validate', exact:true}).click();
  await expect(page.getByText('#1: id=2')).toBeVisible();
  expect(submitted).toEqual({corrections:[{id:1,changes:[['id','2']]}]});
  await page.getByRole('button', {name:'Replay validated rows'}).click();
  await expect(page.getByText('Processed: 1/1 · Succeeded: 1 · Failed: 0')).toBeVisible();
});
