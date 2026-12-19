import { expect, test } from '@playwright/test';
import { readFileSync } from 'node:fs';

for (const kind of ['pipeline', 'workflow'] as const) {
  test(`${kind} setting descriptions can be searched, renamed and saved`, async ({ page }) => {
    const pipeline = kind === 'pipeline';
    const model = {
      kind, name: '設定説明', description: null, parameters: [],
      steps: pipeline
        ? [{ name: '入力', type: 'csv-input', fields: [{ key: 'file', value: '"売上.csv"' }] }, { name: '出力', type: 'csv-output', fields: [{ key: 'file', value: '"out.csv"' }] }]
        : [{ name: '入力', type: 'log', fields: [{ key: 'text', value: '"message"' }] }, { name: '出力', type: 'success', fields: [] }],
      hops: [{ from: '入力', to: '出力', when: pipeline ? 'rows' : 'success' }],
      layout: { 入力: [40, 40], 出力: [400, 40] },
    };
    await page.goto('/#pipeline');
    await page.evaluate((p) => { localStorage.setItem('hoppin.locale', 'en'); localStorage.setItem('hoppin.pipeline', JSON.stringify(p)); }, model);
    await page.reload();
    await expect(page.locator('.status')).toHaveAttribute('data-state', 'ok');
    await page.locator('.node[data-name="入力"]').click();
    const key = pipeline ? 'file' : 'text';
    const detail = page.locator(`.setting-note[data-setting-key="${key}"]`);
    await detail.locator('summary').click();
    const text = detail.locator('textarea');
    await text.fill('日本語の説明\n二行目');
    await text.blur();
    const search = page.getByRole('searchbox', { name: 'Search notes' });
    await search.fill('二行目');
    const result = page.locator('.canvas-note-list .note-link');
    await expect(result).toHaveCount(1);
    await result.click();
    await expect(text).toBeFocused();
    const name = page.locator('.inspector label.field', { hasText: 'Step name' }).locator('input');
    await name.fill('入力変更');
    await name.press('Enter');
    await expect(page.locator('.node[data-name="入力変更"]')).toBeVisible();
    await expect(result).toContainText('入力変更');
    await expect(page.locator('.status')).toHaveAttribute('data-state', 'ok');
    const download = page.waitForEvent('download');
    await page.locator('.toolbar button', { hasText: 'Download' }).click();
    const saved = readFileSync(await (await download).path(), 'utf8');
    expect(saved).toContain('[[setting_notes]]');
    expect(saved).toContain('入力変更');
    await page.locator('input[type=file]').setInputFiles({ name: 'saved.hoppin.toml', mimeType: 'text/plain', buffer: Buffer.from(saved) });
    await page.locator('.node[data-name="入力変更"]').click();
    await expect(page.locator(`.setting-note[data-setting-key="${key}"] textarea`)).toHaveValue('日本語の説明\n二行目');
  });
}
