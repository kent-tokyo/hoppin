import { expect, test } from '@playwright/test';
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const fixture = new URL('../../fixtures/hop/convert/月次処理.hwf', import.meta.url);
const workflow = readFileSync(fixture, 'utf8').replace('</workflow>', `<notepads><notepad>
  <note>月次処理\n確認事項</note><xloc>20</xloc><yloc>24</yloc><width>240</width><heigth>130</heigth>
  <backgroundcolorred>15</backgroundcolorred><backgroundcolorgreen>136</backgroundcolorgreen><backgroundcolorblue>210</backgroundcolorblue>
</notepad></notepads></workflow>`);

async function openEditor(page: import('@playwright/test').Page) {
  await page.goto('/#pipeline');
  await page.evaluate(() => {
    localStorage.setItem('hoppin.locale', 'en');
    localStorage.removeItem('hoppin.pipeline');
  });
  await page.reload();
}

async function verifyWorkflow(page: import('@playwright/test').Page) {
  const action = page.locator('.node[data-name="売上変換"]');
  await expect(action).toBeVisible();
  await expect(action).toHaveCSS('left', '500px');
  await expect(action).toHaveCSS('top', '75px');
  const note = page.locator('.canvas-note').first();
  await expect(note.locator('textarea')).toHaveValue('月次処理\n確認事項');
  await expect(note).toHaveCSS('background-color', 'rgb(15, 136, 210)');
  await expect(note).toHaveCSS('left', '40px');
  await expect(note).toHaveCSS('top', '36px');
  await expect(note).toHaveCSS('width', '480px');
  await expect(note).toHaveCSS('height', '195px');
  await expect(page.locator('section.notes')).toContainText('child pipelines');
}

test('open and save a Hop workflow with notes and child dependencies', async ({ page }) => {
  await openEditor(page);
  await page.locator('input[type=file]').setInputFiles({ name: 'monthly.HWF', mimeType: 'application/xml', buffer: Buffer.from(workflow) });
  await verifyWorkflow(page);
  const download = page.waitForEvent('download');
  await page.locator('.toolbar button', { hasText: 'Download' }).click();
  const saved = readFileSync(await (await download).path(), 'utf8');
  expect(saved).toContain('[[actions]]');
  expect(saved).toContain('[[canvas_notes]]');
  expect(saved).toContain('売上変換.hoppin.toml');
  await page.locator('input[type=file]').setInputFiles({ name: 'saved.hoppin.toml', mimeType: 'text/plain', buffer: Buffer.from(saved) });
  await expect(page.locator('.canvas-note textarea')).toHaveValue('月次処理\n確認事項');
  await expect(page.locator('.node[data-name="売上変換"]')).toHaveCSS('left', '500px');
});

test('find and open a Hop workflow from the server folder', async ({ page }) => {
  writeFileSync(join(import.meta.dirname, '.work', 'sample.HWF'), workflow);
  await openEditor(page);
  await page.locator('.toolbar button', { hasText: 'Find' }).click();
  const row = page.locator('section.find tbody tr').filter({ hasText: 'sample.HWF' });
  await expect(row).toBeVisible();
  await expect(row).toContainText('Apache Hop');
  await row.getByRole('button', { name: /Open/ }).click();
  await verifyWorkflow(page);
});
