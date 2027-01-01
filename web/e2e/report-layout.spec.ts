import { expect, test } from '@playwright/test';

test('a report-style CSV shows its layout and makes a pipeline', async ({ page }, testInfo) => {
  await page.goto('/#inspect');
  await page.evaluate(() => localStorage.setItem('hoppin.locale', 'ja'));
  await page.reload();
  await page.locator('input[type=file]').setInputFiles({
    name: 'report.csv',
    mimeType: 'text/csv',
    buffer: Buffer.from('株式会社サンプル\n2026年12月\n商品,数量\nA,1\n商品,数量\nB,2\n合計,3\n※注\n'),
  });
  const layout = page.getByRole('region', { name: '帳票の構造' });
  await expect(layout).toContainText('ヘッダー: 3行目');
  await expect(layout).toContainText('合計行の可能性 1');
  await layout.getByRole('checkbox', { name: '合計行を除外する' }).check();
  await page.screenshot({ path: testInfo.outputPath('layout.png'), fullPage: true, animations: 'disabled' });
  await layout.getByRole('button', { name: 'この読み方でパイプラインを作る' }).click();
  await expect(page).toHaveURL(/#pipeline/);
});
