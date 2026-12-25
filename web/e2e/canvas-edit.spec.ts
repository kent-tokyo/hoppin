import { expect, test, type Page } from '@playwright/test';

async function open(page: Page) {
  await page.goto('/#pipeline');
  await page.evaluate(() => {
    localStorage.setItem('hoppin.locale', 'en');
    localStorage.setItem('hoppin.pipeline', JSON.stringify({
      kind: 'pipeline', name: 'canvas', description: null, parameters: [],
      steps: [{ name: 'in', type: 'csv-input', fields: [{ key: 'file', value: '"売上.csv"' }] }, { name: 'out', type: 'csv-output', fields: [{ key: 'file', value: '"o.csv"' }] }],
      hops: [{ from: 'in', to: 'out', when: 'rows' }], layout: { in: [40, 40], out: [480, 40] },
    }));
  });
  await page.reload();
  await expect(page.locator('.status')).toHaveAttribute('data-state', 'ok');
}
const saved = (page: Page) => page.evaluate(() => JSON.parse(localStorage.getItem('hoppin.pipeline')!));

test('selects a rectangle, copies, pastes and deletes several steps', async ({ page }) => {
  await open(page);
  const canvas = (await page.locator('.canvas').boundingBox())!;
  await page.keyboard.down('Shift');
  await page.mouse.move(canvas.x + 10, canvas.y + 10);
  await page.mouse.down();
  await page.mouse.move(canvas.x + 700, canvas.y + 200, { steps: 4 });
  await page.mouse.up();
  await page.keyboard.up('Shift');
  await expect(page.locator('.inspector .kind')).toHaveText('2 steps selected');
  await page.keyboard.press('Control+c');
  await page.keyboard.press('Control+v');
  await expect(page.locator('.node')).toHaveCount(4);
  expect((await saved(page)).hops).toContainEqual({ from: 'in 2', to: 'out 2', when: 'rows' });
  await page.keyboard.press('Delete');
  await expect(page.locator('.node')).toHaveCount(2);
});

test('puts a step into the selected line, or one dropped on the canvas', async ({ page }) => {
  await open(page);
  await page.locator('.edge .hit').dispatchEvent('pointerdown');
  await page.getByRole('navigation', { name: 'Steps' }).getByRole('button', { name: 'Filter rows' }).click();
  await expect(page.locator('.node')).toHaveCount(3);
  const hops = (await saved(page)).hops.map((h: { from: string; to: string }) => `${h.from}>${h.to}`);
  expect(hops).toEqual(['in>Filter rows', 'Filter rows>out']);
  await page.getByRole('navigation', { name: 'Steps' }).getByRole('button', { name: 'Sort', exact: true }).dragTo(page.locator('.canvas'), { targetPosition: { x: 300, y: 300 } });
  await expect(page.locator('.node')).toHaveCount(4);
});

test('zooms the canvas and lists the shortcuts', async ({ page }) => {
  await open(page);
  await page.getByRole('button', { name: 'Zoom out' }).click();
  await expect(page.locator('.zoom-now')).toHaveText('90%');
  const node = (await page.locator('.node[data-name="in"]').boundingBox())!;
  expect(Math.round(node.width)).toBe(166);
  await page.mouse.move(node.x + 20, node.y + 20);
  await page.mouse.down();
  await page.mouse.move(node.x + 20, node.y + 20 + 90, { steps: 3 });
  await page.mouse.up();
  expect((await saved(page)).layout.in[1]).toBeGreaterThanOrEqual(136);
  await page.keyboard.press('?');
  await expect(page.getByRole('dialog', { name: 'Keyboard and mouse' })).toBeVisible();
});
