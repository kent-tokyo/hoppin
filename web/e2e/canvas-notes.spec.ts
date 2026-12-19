import { expect, test } from '@playwright/test';
import { readFileSync } from 'node:fs';

for (const kind of ['pipeline', 'workflow'] as const) {
  test(`${kind} canvas notes can be edited, found, saved and reopened`, async ({ page }) => {
    const model = {
      kind,
      name: '注釈のテスト',
      description: null,
      parameters: [],
      steps: kind === 'pipeline'
        ? [{ name: '入力', type: 'csv-input', fields: [{ key: 'file', value: '"売上.csv"' }] }]
        : [{ name: '完了', type: 'success', fields: [] }],
      hops: [],
      layout: kind === 'pipeline' ? { 入力: [400, 40] } : { 完了: [400, 40] },
      canvas_notes: [
        { text: '日本語\n元の本文', x: 32, y: 40, width: 240, height: 130, hop_source: '{"fontname":"Noto Sans"}' },
        { text: '検索対象', x: 40, y: 240, width: 240, height: 130 },
      ],
    };
    await page.goto('/#pipeline');
    await page.evaluate((pipeline) => {
      localStorage.setItem('hoppin.locale', 'en');
      localStorage.setItem('hoppin.pipeline', JSON.stringify(pipeline));
    }, model);
    await page.reload();
    await expect(page.locator('.status')).toHaveAttribute('data-state', 'ok');
    await expect(page.locator('.canvas-note')).toHaveCount(2);

    await page.getByRole('searchbox', { name: 'Search notes' }).fill('検索');
    const links = page.locator('.canvas-note-list .note-link');
    await expect(links).toHaveCount(1);
    await links.click();
    await expect(page.locator('.canvas-note').nth(1).locator('textarea')).toBeFocused();

    const first = page.locator('.canvas-note').first();
    await first.locator('textarea').fill('日本語\n編集後');
    await first.getByRole('button', { name: /Move note/ }).press('ArrowRight');
    await first.getByRole('button', { name: /Resize note/ }).press('ArrowDown');
    const move = await first.getByRole('button', { name: /Move note/ }).boundingBox();
    if (!move) throw new Error('Move handle is not visible');
    await page.mouse.move(move.x + move.width / 2, move.y + move.height / 2);
    await page.mouse.down();
    await page.mouse.move(move.x + move.width / 2 + 24, move.y + move.height / 2 + 16, { steps: 3 });
    await page.mouse.up();
    await expect(first).toHaveCSS('left', '64px');
    await expect(first).toHaveCSS('top', '56px');
    const resize = await first.getByRole('button', { name: /Resize note/ }).boundingBox();
    if (!resize) throw new Error('Resize handle is not visible');
    await page.mouse.move(resize.x + resize.width / 2, resize.y + resize.height / 2);
    await page.mouse.down();
    await page.mouse.move(resize.x + resize.width / 2 + 16, resize.y + resize.height / 2 + 16, { steps: 3 });
    await page.mouse.up();
    await expect(first).toHaveCSS('width', '256px');
    await expect(first).toHaveCSS('height', '154px');
    await page.getByRole('button', { name: 'Add note' }).click();
    await page.locator('.canvas-note').nth(2).locator('textarea').fill('追加');
    await expect(page.locator('.status')).toHaveAttribute('data-state', 'ok');
    const download = page.waitForEvent('download');
    await page.locator('.toolbar button', { hasText: 'Download' }).click();
    const saved = readFileSync(await (await download).path(), 'utf8');
    expect(saved).toContain('[[canvas_notes]]');
    expect(saved).toContain('Noto Sans');
    expect(saved).toContain('x = 64');
    expect(saved).toContain('height = 154');

    await page.locator('input[type=file]').setInputFiles({ name: 'saved.hoppin.toml', mimeType: 'text/plain', buffer: Buffer.from(saved) });
    await expect(page.locator('.canvas-note')).toHaveCount(3);
    await expect(page.locator('.canvas-note').first().locator('textarea')).toHaveValue('日本語\n編集後');
    await expect(page.locator('.canvas-note').nth(2).locator('textarea')).toHaveValue('追加');
    await page.locator('.canvas-note').nth(2).getByRole('button', { name: 'Delete note' }).click();
    await expect(page.locator('.canvas-note')).toHaveCount(2);
    await page.getByRole('button', { name: 'Undo' }).click();
    await expect(page.locator('.canvas-note')).toHaveCount(3);
  });
}
