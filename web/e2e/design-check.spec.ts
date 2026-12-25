import { expect, test } from '@playwright/test';
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';

const work = join(import.meta.dirname, '.work');
const load = (output: string) => `
[[steps]]
name = "read"
type = "csv-input"
file = "売上.csv"

[[steps]]
name = "write"
type = "db-output"
url = "sqlite://design.db"
table = "SALES"
${output}
`;
const WORKFLOW = `
name = "月次の取り込み"

[[actions]]
name = "開始"
type = "log"
text = "start"
parallel = true

[[actions]]
name = "全件入れ替え"
type = "pipeline"
file = "replace.hoppin.toml"

[[actions]]
name = "追加分"
type = "pipeline"
file = "add.hoppin.toml"

[[actions]]
name = "知らせる"
type = "log"
text = "failed"

[[hops]]
from = "開始"
to = "全件入れ替え"

[[hops]]
from = "開始"
to = "追加分"

[[hops]]
from = "追加分"
to = "知らせる"
when = "failure"
`;

async function openWith(page: import('@playwright/test').Page, text: string, locale = 'en') {
  await page.goto('/#pipeline');
  await page.evaluate((l) => {
    localStorage.setItem('hoppin.locale', l);
    localStorage.removeItem('hoppin.pipeline');
  }, locale);
  await page.reload();
  await page
    .locator('input[type=file]')
    .setInputFiles({ name: 'x.hoppin.toml', mimeType: 'text/plain', buffer: Buffer.from(text) });
}

test('the design check lists what to fix and leads to the action', async ({ page }) => {
  writeFileSync(join(work, 'replace.hoppin.toml'), load('truncate = true'));
  writeFileSync(join(work, 'add.hoppin.toml'), load(''));
  await openWith(page, WORKFLOW);
  const check = page.locator('details.design');
  await expect(check.locator('summary')).toContainText('2 to fix');
  await expect(check).toContainText('one of them replaces or deletes SALES');
  const ends = check.getByRole('button', { name: /When “追加分” fails, “知らせる” runs/ });
  await ends.click();
  await expect(page.locator('.node[data-name="追加分"]')).toHaveClass(/selected/);
  if (process.env.SHOT) {
    await page.evaluate(() => localStorage.setItem('hoppin.locale', 'ja'));
    await page.reload();
    await expect(check).toBeVisible();
    await page.screenshot({ path: process.env.SHOT });
  }
});

test('notes stay folded, and a sound pipeline shows nothing', async ({ page }) => {
  await openWith(page, `name = "x"\n${load('')}`);
  const check = page.locator('details.design');
  await expect(check.locator('summary')).toContainText('1 to know');
  await expect(check.locator('li')).toBeHidden();
  await openWith(page, `name = "x"\n${load('mode = "upsert"\nkeys = ["店舗"]')}`);
  await expect(page.locator('.toolbar .status')).toHaveAttribute('data-state', 'ok');
  await expect(check).toHaveCount(0);
});
