import { expect, test } from '@playwright/test';

test.use({ viewport: { width: 390, height: 844 } });

test('on a phone the canvas comes first and nothing is wider than the screen', async ({ page }) => {
  await page.goto('/#pipeline');
  await page.evaluate(() => {
    localStorage.setItem('hoppin.locale', 'en');
    localStorage.removeItem('hoppin.pipeline');
  });
  await page.reload();
  const palette = page.getByRole('navigation', { name: 'Steps' });
  await expect(palette).toBeHidden();
  await expect(page.locator('.canvas')).toBeInViewport();
  await page.getByRole('button', { name: 'Add a step' }).click();
  await palette.getByRole('button', { name: 'CSV input' }).click();
  await expect(palette).toBeHidden();
  await expect(page.locator('.node')).toHaveCount(1);

  for (const view of ['#pipeline', '#/library']) {
    await page.goto(`/${view}`);
    await page.waitForLoadState('networkidle');
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390);
  }
});
