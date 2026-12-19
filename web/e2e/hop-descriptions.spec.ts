import { expect, test } from '@playwright/test';
import { readFileSync } from 'node:fs';

for (const kind of ['pipeline', 'workflow'] as const) {
  test(`edit a Hop ${kind} description and reopen it`, async ({ page }) => {
    const pipeline = kind === 'pipeline';
    const fixture = new URL(pipeline ? '../../fixtures/hop/convert/売上変換.hpl' : '../../fixtures/hop/convert/月次処理.hwf', import.meta.url);
    const source = readFileSync(fixture, 'utf8');
    const original = pipeline
      ? '<name>売上CSV</name>\n    <type>CSVInput</type>\n    <description/>'
      : '<name>売上変換</name>\n      <description/>';
    const replacement = original.replace('<description/>', '<description>取込の説明\n二行目 &amp; 注意</description>');
    if (!source.includes(original)) throw new Error('Fixture changed');
    const xml = source.replace(original, replacement);
    await page.goto('/#pipeline');
    await page.evaluate(() => { localStorage.setItem('hoppin.locale', 'en'); localStorage.removeItem('hoppin.pipeline'); });
    await page.reload();
    await page.locator('input[type=file]').setInputFiles({
      name: pipeline ? 'sample.hpl' : 'sample.hwf', mimeType: 'application/xml', buffer: Buffer.from(xml),
    });
    const name = pipeline ? '売上CSV' : '売上変換';
    await page.locator(`.node[data-name="${name}"]`).focus();
    await page.locator(`.node[data-name="${name}"]`).press('Enter');
    const description = page.locator('.inspector label.field').filter({ hasText: 'Description' }).locator('textarea');
    await expect(description).toHaveValue('取込の説明\n二行目 & 注意');
    await description.fill('更新後\n日本語の説明');
    await description.blur();
    await expect(page.locator('.status')).toHaveAttribute('data-state', 'ok');
    const download = page.waitForEvent('download');
    await page.locator('.toolbar button', { hasText: 'Download' }).click();
    const saved = readFileSync(await (await download).path(), 'utf8');
    expect(saved).toContain('note = ');
    expect(saved).toContain('更新後');
    await page.locator('input[type=file]').setInputFiles({ name: 'saved.hoppin.toml', mimeType: 'text/plain', buffer: Buffer.from(saved) });
    await page.locator(`.node[data-name="${name}"]`).focus();
    await page.locator(`.node[data-name="${name}"]`).press('Enter');
    await expect(description).toHaveValue('更新後\n日本語の説明');
  });
}
