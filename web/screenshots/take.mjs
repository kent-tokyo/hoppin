// Takes the screenshots shown in the READMEs, one set per language, into
// docs/images/. Run it again after a change to the screens:
//
//   npm run build && cargo build -p hoppin   (in web/, then the repository root)
//   npm run screenshots                      (all languages)
//   npm run screenshots -- en ja             (some of them)
//
// HOPPIN_BIN runs another binary, PW_CHROMIUM another Chromium. The Japanese
// and Chinese pictures need CJK fonts (Noto Sans CJK on Linux).
import { chromium } from '@playwright/test';
import { execFileSync, spawn } from 'node:child_process';
import { mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import en from '../src/lib/i18n/en.ts';
import ja from '../src/lib/i18n/ja.ts';
import zhHans from '../src/lib/i18n/zh-Hans.ts';

const root = resolve(import.meta.dirname, '../..');
const images = join(root, 'docs/images');
const exe = process.platform === 'win32' ? 'hoppin.exe' : 'hoppin';
const bin = resolve(process.env.HOPPIN_BIN ?? join(root, 'target/debug', exe));
const PORT = 4595;
const URL = `http://127.0.0.1:${PORT}`;

// The sample data and names of each language. The English README has no
// Japanese or Chinese text, so its picture shows European data.
const LANGS = {
  en: {
    ui: en,
    encoding: 'windows-1252',
    file: 'sales_202611.csv',
    title: 'Branch sales',
    columns: ['branch', 'product', 'sale_date', 'quantity', 'amount'],
    branches: ['München', 'Zürich', 'Málaga', 'Århus', 'Genève'],
    products: ['Café crème', 'Jalapeño sauce', 'Müsli', 'Crème brûlée', 'Smørrebrød'],
    steps: ['Sales', 'Valid sales', 'Total by branch', 'Branch totals', 'Returns'],
    totals: ['sales', 'orders'],
    outputs: ['branch_totals.xlsx', 'returns.csv'],
  },
  ja: {
    ui: ja,
    encoding: 'cp932',
    file: '売上明細_202611.csv',
    title: '支店別売上',
    columns: ['支店', '商品', '売上日', '数量', '金額'],
    branches: ['東京', '大阪', '名古屋', '札幌', '福岡'],
    products: ['りんごジュース', '緑茶', 'コーヒー豆', '抹茶ラテ', '麦茶'],
    steps: ['売上明細', '有効な売上', '支店ごとに集計', '支店別売上', '返品'],
    totals: ['売上', '件数'],
    outputs: ['支店別売上.xlsx', '返品.csv'],
  },
  'zh-Hans': {
    ui: zhHans,
    encoding: 'gb18030',
    file: '销售明细_202611.csv',
    title: '分店销售额',
    columns: ['分店', '商品', '销售日期', '数量', '金额'],
    branches: ['北京', '上海', '广州', '深圳', '成都'],
    products: ['苹果汁', '绿茶', '咖啡豆', '乌龙茶', '酸梅汤'],
    steps: ['销售明细', '有效销售', '按分店汇总', '分店销售额', '退货'],
    totals: ['销售额', '订单数'],
    outputs: ['分店销售额.xlsx', '退货.csv'],
  },
};

/** 1,200 rows, the same on every run; every 24th is a return. */
function csv(l) {
  const lines = [l.columns.join(',')];
  for (let i = 0; i < 1200; i++) {
    const quantity = ((i * 7) % 9) + 1;
    const price = [480, 650, 1280, 720, 390][(i * 3) % 5];
    const day = String((i % 30) + 1).padStart(2, '0');
    const sign = i % 24 === 23 ? -1 : 1;
    lines.push([l.branches[[0, 1, 2, 0, 3, 1, 4, 0, 2, 1, 0][(i + (i >> 3)) % 11]], l.products[(i * 3) % 5], `2026-11-${day}`, quantity * sign, quantity * price * sign].join(','));
  }
  return `${lines.join('\n')}\n`;
}

function pipeline(l) {
  const [read, valid, total, out, returns] = l.steps;
  const [branch, , , , amount] = l.columns;
  const text = (v) => JSON.stringify(v);
  const file = (v) => [{ key: 'file', value: text(v) }];
  return {
    kind: 'pipeline', name: l.title, description: null, parameters: [],
    steps: [
      { name: read, type: 'csv-input', fields: file(l.file) },
      { name: valid, type: 'filter', fields: [{ key: 'condition', value: text(`${amount} >= 0`) }] },
      { name: total, type: 'group-by', fields: [
        { key: 'group', value: `[${text(branch)}]` },
        { key: 'aggregates', value: `{ ${text(l.totals[0])} = ${text(`sum(${amount})`)}, ${text(l.totals[1])} = "count()" }` },
      ] },
      { name: out, type: 'excel-output', fields: file(l.outputs[0]) },
      { name: returns, type: 'csv-output', fields: file(l.outputs[1]) },
    ],
    hops: [
      { from: read, to: valid, when: 'rows' },
      { from: valid, to: total, when: 'true' },
      { from: valid, to: returns, when: 'false' },
      { from: total, to: out, when: 'rows' },
    ],
    layout: { [read]: [20, 110], [valid]: [285, 110], [total]: [585, 20], [out]: [845, 20], [returns]: [585, 210] },
  };
}

async function serve(cwd) {
  const child = spawn(bin, ['serve', '--port', String(PORT), '--no-keychain', '--no-history'], { cwd, stdio: 'inherit' });
  let exited = false;
  child.on('exit', () => (exited = true));
  for (let i = 0; i < 100 && !exited; i++) {
    if (await fetch(URL).then((r) => r.ok, () => false)) return child;
    await new Promise((r) => setTimeout(r, 100));
  }
  child.kill();
  throw new Error(`hoppin serve did not start on port ${PORT}`);
}

async function shoot(page, name) {
  await page.mouse.move(0, 0);
  await page.evaluate(() => document.activeElement?.blur());
  const path = join(images, `${name}.png`);
  await page.screenshot({ path, animations: 'disabled' });
  console.log(path);
}

async function take(browser, lang) {
  const l = LANGS[lang];
  // The page shows this path, so it is the same on every run. Fails if it exists.
  const work = join(tmpdir(), 'hoppin-demo');
  mkdirSync(work);
  let server;
  try {
    writeFileSync(join(work, 'utf8.csv'), csv(l));
    execFileSync(bin, ['convert', 'utf8.csv', l.file, '--to', l.encoding], { cwd: work });
    server = await serve(work);
    const context = await browser.newContext({ viewport: { width: 1840, height: 1000 }, deviceScaleFactor: 2, colorScheme: 'light' });
    await context.addInitScript(([locale, p]) => {
      localStorage.setItem('hoppin.locale', locale);
      localStorage.setItem('hoppin.pipeline', p);
    }, [lang, JSON.stringify(pipeline(l))]);
    const page = await context.newPage();
    page.on('dialog', (d) => d.accept());

    // The pipeline after a run, with the rows of the selected step.
    await page.goto(`${URL}/#pipeline`);
    await page.locator('.status[data-state="ok"]').waitFor();
    await page.locator('.toolbar').getByRole('button', { name: l.ui['pe.runNow'], exact: true }).click();
    await page.getByRole('dialog').getByRole('button', { name: l.ui['pe.runNow'], exact: true }).click();
    await page.locator('.banner.ok').waitFor();
    await page.locator('.banner.ok button.icon').click();
    await page.locator(`.node[data-name="${l.steps[2]}"]`).click();
    await page.locator('.preview-btn').click();
    await page.locator('section.preview tbody tr').first().waitFor();
    await shoot(page, `pipeline-editor.${lang}`);

    // A file in a legacy encoding, as Hoppin reads it.
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${URL}/#inspect`);
    await page.locator('input[type=file]').setInputFiles({
      name: l.file, mimeType: 'text/csv', buffer: readFileSync(join(work, l.file)),
    });
    await page.locator('section.table-panel tbody tr').first().waitFor();
    await shoot(page, `check-file.${lang}`);
    await context.close();
  } finally {
    if (server) {
      const gone = new Promise((r) => server.on('exit', r));
      server.kill();
      await gone;
    }
    rmSync(work, { recursive: true, force: true });
  }
}

const wanted = process.argv.slice(2);
const unknown = wanted.filter((l) => !(l in LANGS));
if (unknown.length) throw new Error(`Unknown language: ${unknown.join(', ')} (known: ${Object.keys(LANGS).join(', ')})`);
mkdirSync(images, { recursive: true });
const browser = await chromium.launch({ executablePath: process.env.PW_CHROMIUM });
try {
  for (const lang of wanted.length ? wanted : Object.keys(LANGS)) await take(browser, lang);
} finally {
  await browser.close();
}
