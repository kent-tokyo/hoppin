import { expect, test } from '@playwright/test';

test('switches runtime overrides without saving them in the definition', async ({ page }) => {
  await page.goto('/#pipeline');
  await page.evaluate(() => {
    localStorage.setItem('hoppin.locale', 'en');
    localStorage.setItem('hoppin.pipeline', JSON.stringify({
      kind:'pipeline', name:'profile test', description:null,
      parameters:[['INPUT', 'default.csv'], ['API_TOKEN', '']],
      steps:[{name:'Input', type:'csv-input', fields:[{key:'file', value:'"${INPUT}"'}]},
             {name:'Output', type:'csv-output', fields:[{key:'file', value:'"out.csv"'}]}],
      hops:[{from:'Input', to:'Output', when:'rows'}], layout:{Input:[40,40],Output:[280,40]},
    }));
  });
  await page.reload();
  await expect(page.locator('.status')).toHaveAttribute('data-state', 'ok');
  await page.locator('.runtime-environments summary').click();
  const selector = page.locator('.runtime-environments select');
  await selector.selectOption('development');
  const input = page.getByLabel('Override INPUT');
  const token = page.getByLabel('Override API_TOKEN');
  await input.fill('dev.csv');
  await token.fill('private-token');
  await expect(input).toHaveAttribute('type', 'password');
  await selector.selectOption('test');
  await expect(input).toHaveValue('');
  await input.fill('test.csv');
  await selector.selectOption('development');
  await expect(input).toHaveValue('dev.csv');

  await page.route('**/api/pipeline/preview', route => route.fulfill({status:200, contentType:'application/json', body:JSON.stringify({
    step:'Input', problem:null, blocked:null, routes:[{to:'Output', when:'rows', columns:[{name:'value', type:'string'}], rows:[['dev-row']], total:1}], counts:[], base_dir:'.', millis:1,
  })}));
  const environment = page.locator('.runtime-environments summary');
  await environment.click(); // close: it floats over the settings panel
  await page.locator('.node[data-name="Input"]').click();
  const previewRequest = page.waitForRequest(r => r.url().endsWith('/api/pipeline/preview') && r.method() === 'POST');
  await page.getByRole('button', {name:'Preview rows'}).click();
  expect((await previewRequest).postDataJSON().secrets).toContainEqual(['INPUT', 'dev.csv']);
  await expect(page.getByText('dev-row')).toBeVisible();
  await environment.click();
  await selector.selectOption('test');
  await expect(page.getByText('The definition or runtime values changed since this preview')).toBeVisible();
  await selector.selectOption('development');
  await environment.click();

  await page.route('**/api/pipeline/run', route => route.fulfill({status:400, contentType:'application/json', body:JSON.stringify({message:'test stopped'})}));
  page.on('dialog', dialog => dialog.accept());
  const request = page.waitForRequest(r => r.url().endsWith('/api/pipeline/run') && r.method() === 'POST');
  await page.getByRole('button', {name:'Run', exact:true}).click();
  await page.getByRole('dialog').getByRole('button', { name: 'Run', exact: true }).click();
  const body = (await request).postDataJSON();
  expect(body.secrets).toContainEqual(['INPUT', 'dev.csv']);
  expect(body.secrets).toContainEqual(['API_TOKEN', 'private-token']);
  expect(body.pipeline.parameters).toContainEqual(['INPUT', 'default.csv']);
  expect(JSON.stringify(body.pipeline)).not.toContain('private-token');
  expect(await page.evaluate(() => localStorage.getItem('hoppin.pipeline'))).not.toContain('private-token');

  await page.reload();
  await page.locator('.runtime-environments summary').click();
  await expect(page.locator('.runtime-environments select')).toHaveValue('default');
  await page.locator('.runtime-environments select').selectOption('development');
  await expect(page.getByLabel('Override INPUT')).toHaveValue('');
  await page.getByLabel('Override INPUT').fill('temporary.csv');
  await page.locator('input[type=file]').setInputFiles({name:'another.toml', mimeType:'application/toml', buffer:Buffer.from('name = "Another"\n[parameters]\nINPUT = "new.csv"\n[[steps]]\nname = "read"\ntype = "csv-input"\nfile = "${INPUT}"\n')});
  await expect(page.locator('.toolbar h1')).toHaveText('Another');
  await expect(page.locator('.runtime-environments select')).toHaveValue('default');
  await page.locator('.runtime-environments select').selectOption('development');
  await expect(page.getByLabel('Override INPUT')).toHaveValue('');
});
