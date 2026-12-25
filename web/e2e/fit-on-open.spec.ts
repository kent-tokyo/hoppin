import { expect, test } from '@playwright/test';

test('a wide pipeline is shrunk to show every step when opened', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/#pipeline');
  await page.evaluate(() => {
    localStorage.setItem('hoppin.locale', 'en');
    const names = ['a', 'b', 'c', 'd'];
    localStorage.setItem(
      'hoppin.pipeline',
      JSON.stringify({
        name: 'wide',
        description: null,
        parameters: [],
        steps: names.map((name) => ({ name, type: 'filter', fields: [] })),
        hops: [],
        layout: Object.fromEntries(names.map((n, i) => [n, [40 + i * 260, 40]])),
      }),
    );
  });
  await page.reload();
  await expect(page.locator('.node[data-name="d"]')).toBeInViewport({ ratio: 1 });
  await expect(page.getByText('100%', { exact: true })).toHaveCount(0);
});
