import { expect, test } from '@playwright/test';
import { readFileSync } from 'node:fs';

for (const kind of ['pipeline', 'workflow'] as const) {
  test(`${kind} source comments are retained and saving warns about XML`, async ({ page }) => {
    const pipeline = kind === 'pipeline';
    const fixture = new URL(pipeline ? '../../fixtures/hop/convert/売上変換.hpl' : '../../fixtures/hop/convert/月次処理.hwf', import.meta.url);
    const tag = pipeline ? 'pipeline' : 'workflow';
    const source = readFileSync(fixture, 'utf8')
      .replace(`<${tag}>`, `<!-- 前\r\n後 --><${tag}><!-- 本文の注釈 -->`)
      .replace(`</${tag}>`, `<!-- 最後 --></${tag}><!-- 文書末尾 -->`);
    await page.goto('/#pipeline');
    await page.evaluate(() => { localStorage.setItem('hoppin.locale', 'en'); localStorage.removeItem('hoppin.pipeline'); });
    await page.reload();
    await page.locator('input[type=file]').setInputFiles({
      name: pipeline ? 'comment.hpl' : 'comment.hwf', mimeType: 'application/xml', buffer: Buffer.from(source),
    });
    await expect(page.locator('section.notes')).toContainText('XML comments are saved as metadata');
    const comments = page.locator('.source-comments');
    await comments.locator('summary').click();
    await expect(comments.locator('pre')).toHaveCount(4);
    await expect(comments).toContainText('本文の注釈');
    let warning = '';
    page.once('dialog', async (dialog) => { warning = dialog.message(); await dialog.dismiss(); });
    await page.locator('.toolbar button', { hasText: 'Download' }).click();
    expect(warning).toContain('original XML cannot be recreated');
    page.once('dialog', (dialog) => dialog.accept());
    const download = page.waitForEvent('download');
    await page.locator('.toolbar button', { hasText: 'Download' }).click();
    const saved = readFileSync(await (await download).path(), 'utf8');
    expect(saved.match(/\[\[source_comments\]\]/g)).toHaveLength(4);
    expect(saved).toContain('前\\r\\n後');
    expect(saved).toContain('本文の注釈');
    await page.locator('input[type=file]').setInputFiles({ name: 'saved.hoppin.toml', mimeType: 'text/plain', buffer: Buffer.from(saved) });
    await expect(page.locator('.source-comments summary')).toContainText('(4)');
    page.once('dialog', async (dialog) => { warning = dialog.message(); await dialog.dismiss(); });
    await page.locator('.toolbar button', { hasText: 'Download' }).click();
    expect(warning).toContain('original XML cannot be recreated');
  });
}

test('a preserved generated header alone downloads without a comment warning', async ({ page }) => {
  const source = `[[steps]]
name = 'input'
type = 'csv-input'
file = 'in.csv'

[[source_comments]]
parent = '/'
before_child = 0
text_offset = 0
text = 'Configured license header'
generated_header = true
`;
  await page.goto('/#pipeline');
  await page.evaluate(() => { localStorage.setItem('hoppin.locale', 'en'); localStorage.removeItem('hoppin.pipeline'); });
  await page.reload();
  await page.locator('input[type=file]').setInputFiles({ name: 'header.hoppin.toml', mimeType: 'text/plain', buffer: Buffer.from(source) });
  await expect(page.locator('.source-comments summary')).toContainText('(1)');
  let warned = false;
  page.on('dialog', async dialog => { warned = true; await dialog.dismiss(); });
  const download = page.waitForEvent('download');
  await page.locator('.toolbar button', { hasText: 'Download' }).click();
  const saved = readFileSync(await (await download).path(), 'utf8');
  expect(warned).toBe(false);
  expect(saved).toContain('Configured license header');
  expect(saved).toContain('generated_header = true');
});
