import { expect, test, type Page } from '@playwright/test';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';

const WORK = join(import.meta.dirname, '.work');

/** Opens the editor with `pipeline` as the saved copy. */
async function openWith(page: Page, pipeline: object | null, valid = true) {
  await page.goto('/#pipeline');
  await page.evaluate((p) => {
    localStorage.setItem('hoppin.locale', 'en');
    if (p) localStorage.setItem('hoppin.pipeline', JSON.stringify(p));
    else localStorage.removeItem('hoppin.pipeline');
  }, pipeline);
  await page.reload();
  await expect(page.locator('.editor .toolbar')).toBeVisible();
  if (pipeline) await expect(page.locator('.status')).toHaveAttribute('data-state', valid ? 'ok' : 'bad');
}

const field = (key: string, value: string) => ({ key, value });

/** csv-input → filter → csv-output, read from and written to e2e/.work. */
const FILTER = {
  kind: 'pipeline',
  name: '東京の売上',
  description: null,
  parameters: [],
  steps: [
    { name: '売上', type: 'csv-input', fields: [field('file', '"売上.csv"')] },
    { name: '東京', type: 'filter', fields: [field('condition', '"店舗 = \'東京\'"')] },
    { name: '出力', type: 'csv-output', fields: [field('file', '"東京.csv"')] },
  ],
  hops: [
    { from: '売上', to: '東京', when: 'rows' },
    { from: '東京', to: '出力', when: 'rows' },
  ],
  layout: { 売上: [40, 40], 東京: [280, 40], 出力: [520, 40] },
};

async function toml(page: Page): Promise<string> {
  const button = page.locator('.toolbar button', { hasText: 'TOML' });
  if ((await button.getAttribute('aria-pressed')) !== 'true') await button.click();
  const pre = page.locator('pre.toml');
  await expect(pre).toBeVisible();
  return pre.innerText();
}

test('renaming a step keeps a table with the same name', async ({ page }) => {
  await openWith(page, {
    kind: 'pipeline',
    name: '売上登録',
    description: null,
    parameters: [['DB_URL', 'sqlite://売上.db']],
    steps: [
      { name: '売上', type: 'csv-input', fields: [field('file', '"売上.csv"')] },
      { name: '登録', type: 'db-output', fields: [field('url', '"${DB_URL}"'), field('table', '"売上"')] },
    ],
    hops: [{ from: '売上', to: '登録', when: 'rows' }],
    layout: { 売上: [40, 40], 登録: [280, 40] },
  });
  await page.locator('.node[data-name="売上"]').click();
  const name = page.locator('.inspector label.field', { hasText: 'Step name' }).locator('input');
  await name.fill('売上読込');
  await name.press('Enter');
  await expect(page.locator('.node[data-name="売上読込"]')).toBeVisible();

  await toml(page);
  // The TOML follows the edit once the server has checked it.
  await expect(page.locator('pre.toml')).toContainText('name = "売上読込"');
  const text = await toml(page);
  expect(text).toContain('table = "売上"');
  expect(text).toContain('file = "売上.csv"');
  expect(text).not.toContain('table = "売上読込"');
  expect(text).toMatch(/from = "売上読込"\s*\nto = "登録"/);
});

test('the TOML shown, downloaded and reopened is the same', async ({ page }) => {
  await openWith(page, FILTER);
  const shown = await toml(page);

  const download = page.waitForEvent('download');
  await page.locator('.toolbar button', { hasText: 'Download' }).click();
  const saved = readFileSync(await (await download).path(), 'utf8');
  expect(saved).toBe(shown);
  expect(saved).toContain('[layout]');

  // Open the downloaded file in a fresh editor.
  await openWith(page, null);
  await page.locator('input[type=file]').setInputFiles({
    name: 'pipeline.hoppin.toml',
    mimeType: 'text/plain',
    buffer: Buffer.from(saved),
  });
  await expect(page.locator('.node[data-name="東京"]')).toBeVisible();
  expect(await toml(page)).toBe(saved);

  // And after a reload, from the copy the page keeps.
  await page.reload();
  expect(await toml(page)).toBe(saved);
});

/** Run, then the page's own question about what is written. */
async function pressRun(page: Page) {
  await page.locator('.toolbar button', { hasText: /^\s*Run\s*$/ }).click();
  await page.getByRole('dialog').getByRole('button', { name: 'Run', exact: true }).click();
}

test('a step can be previewed and the pipeline run', async ({ page }) => {
  await openWith(page, FILTER);
  await page.locator('.node[data-name="東京"]').click();
  await page.locator('.inspector button', { hasText: 'Preview rows' }).click();
  const preview = page.locator('section.preview', { hasText: 'Rows from 東京' });
  await expect(preview).toBeVisible();
  await expect(preview.locator('tbody tr')).toHaveCount(2);
  await expect(preview).toContainText('ぶどう');
  await expect(preview).not.toContainText('みかん');

  page.on('dialog', (d) => d.accept());
  await pressRun(page);
  await expect(page.locator('.banner.ok')).toContainText('read 4 rows, wrote 2');
  expect(readFileSync(join(WORK, '東京.csv'), 'utf8')).toBe('店舗,商品,金額\n東京,りんご,1200\n東京,ぶどう,3000\n');
});

test('a workflow can be built from the palette and run', async ({ page }) => {
  await openWith(page, null);
  await page.locator('.menu-wrap > .btn').click();
  await page.locator('.menu button', { hasText: /^Workflow/ }).click();
  await page.locator('.palette button', { hasText: 'Write to log' }).first().click();
  const text = page.locator('.inspector label.field', { hasText: 'text' }).locator('input, textarea').first();
  await text.fill('月次処理');
  await text.press('Tab');
  await expect(page.locator('.status')).toHaveAttribute('data-state', 'ok');

  page.on('dialog', (d) => d.accept());
  await pressRun(page);
  await expect(page.locator('.banner.ok')).toContainText('1 actions ran');
  expect(await toml(page)).toContain('[[actions]]');
});

test('the step a run stopped at is marked and selected', async ({ page }) => {
  const broken = structuredClone(FILTER);
  broken.steps[1].fields = [field('condition', '"地域 = \'東京\'"')];
  await openWith(page, broken);
  page.on('dialog', (d) => d.accept());
  await pressRun(page);
  await expect(page.locator('.banner.bad')).toContainText('地域');
  const node = page.locator('.node[data-name="東京"]');
  await expect(node).toHaveClass(/bad/);
  await expect(node).toContainText('Stopped here');
  await expect(node).toHaveClass(/selected/);
  await expect(page.locator('.node[data-name="出力"]')).not.toHaveClass(/bad/);
});

test('undo and redo', async ({ page }) => {
  await openWith(page, FILTER);
  const undo = page.locator('.toolbar button[aria-label^="Undo"]');
  const redo = page.locator('.toolbar button[aria-label^="Redo"]');
  await expect(undo).toBeDisabled();

  await page.locator('.node[data-name="東京"]').click();
  await page.keyboard.press('Delete');
  await expect(page.locator('.node')).toHaveCount(2);
  await page.locator('.node[data-name="出力"]').click();
  const name = page.locator('.inspector label.field', { hasText: 'Step name' }).locator('input');
  await name.fill('結果');
  await name.press('Enter');
  await expect(page.locator('.node[data-name="結果"]')).toBeVisible();

  await page.locator('.canvas').click({ position: { x: 5, y: 5 } });
  await page.keyboard.press('Control+z');
  await expect(page.locator('.node[data-name="出力"]')).toBeVisible();
  await undo.click();
  await expect(page.locator('.node')).toHaveCount(3);
  await expect(undo).toBeDisabled();
  expect(await toml(page)).toContain('condition = "店舗 = \'東京\'"');

  await redo.click();
  await expect(page.locator('.node')).toHaveCount(2);
  await page.keyboard.press('Control+Shift+z');
  await expect(page.locator('.node[data-name="結果"]')).toBeVisible();
  await expect(redo).toBeDisabled();
});

test('arrange lays the steps out along the hops, and can be undone', async ({ page }) => {
  await openWith(page, { ...FILTER, layout: { 売上: [600, 300], 東京: [40, 40], 出力: [300, 500] } });
  const left = (name: string) => page.locator(`.node[data-name="${name}"]`).evaluate((n) => (n as HTMLElement).offsetLeft);
  await page.locator('.toolbar button[aria-label="Arrange the steps"]').click();
  await expect.poll(() => left('売上')).toBe(48);
  expect(await left('東京')).toBeGreaterThan(48);
  expect(await left('出力')).toBeGreaterThan(await left('東京'));
  await page.locator('.toolbar button[aria-label^="Undo"]').click();
  await expect.poll(() => left('売上')).toBe(600);
});

test('columns are picked, renamed and typed from the columns coming in', async ({ page }) => {
  await openWith(page, {
    ...FILTER,
    steps: [
      FILTER.steps[0],
      { name: '選択', type: 'select', fields: [] },
      { name: '名前', type: 'rename', fields: [] },
      { name: '型', type: 'cast', fields: [] },
      { name: '出力', type: 'csv-output', fields: [field('file', '"列.csv"')] },
    ],
    hops: [
      { from: '売上', to: '選択', when: 'rows' },
      { from: '選択', to: '名前', when: 'rows' },
      { from: '名前', to: '型', when: 'rows' },
      { from: '型', to: '出力', when: 'rows' },
    ],
    layout: {},
  }, false);
  const map = page.locator('.colmap');

  await page.locator('.node[data-name="選択"]').click();
  await map.locator('button', { hasText: 'Read columns from 売上' }).click();
  await map.getByLabel('Keep: 金額').check();
  await map.getByLabel('Keep: 店舗').check();
  await toml(page);
  await expect(page.locator('pre.toml')).toContainText('columns = ["店舗", "金額"]');

  await page.locator('.node[data-name="名前"]').click();
  await map.locator('button', { hasText: 'Read columns from 選択' }).click();
  await expect(map.locator('tbody tr')).toHaveCount(2);
  await map.getByLabel('New name: 金額').fill('売上金額');
  await map.getByLabel('New name: 金額').press('Enter');
  await expect(page.locator('pre.toml')).toContainText('columns = { "金額" = "売上金額" }');

  await page.locator('.node[data-name="型"]').click();
  await map.locator('button', { hasText: 'Read columns from 名前' }).click();
  await map.getByLabel('Type: 売上金額').fill('decimal(12,2)');
  await map.getByLabel('Type: 売上金額').press('Enter');
  await expect(page.locator('pre.toml')).toContainText('columns = { "売上金額" = "decimal(12,2)" }');

  page.on('dialog', (d) => d.accept());
  await pressRun(page);
  await expect(page.locator('.banner.ok')).toBeVisible();
  expect(readFileSync(join(WORK, '列.csv'), 'utf8').split('\n')[0]).toBe('店舗,売上金額');
});

test('runs are listed in the history kept on disk', async ({ page }) => {
  await openWith(page, FILTER);
  page.on('dialog', (d) => d.accept());
  await pressRun(page);
  await expect(page.locator('.banner.ok')).toBeVisible();
  await page.locator('.toolbar button', { hasText: 'History' }).click();
  const history = page.locator('section.history');
  await expect(history).toContainText('kept 90 days in');
  await expect(history).toContainText('history.sqlite');
  const row = history.locator('tbody tr').first();
  await expect(row).toContainText('東京の売上');
  await expect(row).toContainText(/Definition [0-9a-f]{7}/);
  expect(existsSync(join(WORK, '.hoppin', 'history.sqlite'))).toBe(true);

  const [download] = await Promise.all([page.waitForEvent('download'), history.getByRole('link', { name: 'CSV' }).click()]);
  expect(download.suggestedFilename()).toMatch(/^hoppin-runs-\d{8}\.csv$/);
  const csv = readFileSync(await download.path(), 'utf8');
  expect(csv.startsWith('\ufeffid,started,name,kind,state')).toBe(true);
  expect(csv).toContain('"東京の売上",pipeline,ok,');
});

test('a long run shows rows per second for each step', async ({ page }) => {
  const lines = ['番号,店舗,金額'];
  for (let i = 0; i < 1_500_000; i++) lines.push(`${i},東京,${i % 1000}`);
  writeFileSync(join(WORK, '大量.csv'), lines.join('\n') + '\n');
  await openWith(page, {
    ...FILTER,
    name: '大量',
    steps: [
      { name: '読込', type: 'csv-input', fields: [field('file', '"大量.csv"')] },
      { name: '出力', type: 'csv-output', fields: [field('file', '"大量_out.csv"')] },
    ],
    hops: [{ from: '読込', to: '出力', when: 'rows' }],
    layout: {},
  });
  // A fast machine may finish before the first 250 ms poll. Preserve the
  // real run and its final answer, but expose two progress samples so the
  // transient rate display can be tested independently of machine speed.
  let samples = 0;
  let release!: () => void;
  const gate = new Promise<void>((resolve) => (release = resolve));
  await page.route(/\/api\/pipeline\/run\/\d+$/, async (route) => {
    const response = await route.fetch();
    if (samples < 2) {
      const status = await response.json();
      samples++;
      await route.fulfill({ response, json: { ...status, done: false, answer: null, millis: samples * 250 } });
    } else {
      await gate;
      await route.fulfill({ response });
    }
  });
  page.on('dialog', (d) => d.accept());
  await pressRun(page);
  try {
    await expect(page.locator('.node[data-name="出力"] .rate')).toContainText(/rows\/s/, { timeout: 15_000 });
  } finally {
    release();
  }
  await expect(page.locator('.banner.ok')).toContainText('wrote 1,500,000', { timeout: 30_000 });
  await expect(page.locator('.rate')).toHaveCount(0);
});

test('a run can be stopped and writes nothing', async ({ page }) => {
  // A generated input with a per-row calculation stays active long enough
  // to exercise real cancellation without writing a huge fixture file.
  await openWith(page, {
    ...FILTER,
    name: '中断',
    steps: [
      { name: '読込', type: 'data-grid', fields: [field('columns', '["店舗", "金額"]'), field('rows', '[["大阪", "1"]]'), field('repeat', '100000000')] },
      { name: '計算', type: 'calc', fields: [field('columns', '{ "計算" = "to_integer(金額) * 2" }')] },
      { name: '出力', type: 'csv-output', fields: [field('file', '"中断_out.csv"')] },
    ],
    hops: [{ from: '読込', to: '計算', when: 'rows' }, { from: '計算', to: '出力', when: 'rows' }],
    layout: {},
  });
  page.on('dialog', (d) => d.accept());
  await pressRun(page);
  await expect(page.locator('.node[data-name="出力"] .rate')).toBeVisible({ timeout: 15_000 });
  await page.locator('.toolbar button', { hasText: 'Stop' }).click();
  await expect(page.locator('.banner.neutral')).toContainText('Nothing was written', { timeout: 30_000 });
  expect(existsSync(join(WORK, '中断_out.csv'))).toBe(false);
  await expect(page.locator('.toolbar button', { hasText: /^\s*Run\s*$/ })).toBeEnabled();
});

test('rejected rows can be downloaded', async ({ page }) => {
  writeFileSync(join(WORK, '数量.csv'), '品名,数量\nりんご,12\nみかん,3.5\nぶどう,x\n');
  await openWith(page, {
    ...FILTER,
    name: '数量',
    steps: [
      { name: '読込', type: 'csv-input', fields: [field('file', '"数量.csv"')] },
      { name: '型', type: 'cast', fields: [field('columns', '{ "数量" = "integer" }')] },
      { name: '出力', type: 'csv-output', fields: [field('file', '"数量_out.csv"')] },
    ],
    hops: [
      { from: '読込', to: '型', when: 'rows' },
      { from: '型', to: '出力', when: 'rows' },
    ],
    layout: {},
  });
  page.on('dialog', (d) => d.accept());
  await pressRun(page);
  await expect(page.locator('.banner.ok')).toContainText('wrote 1');
  const download = page.waitForEvent('download');
  await page.locator('.banner.ok a', { hasText: 'Download the rejected rows' }).click();
  const csv = readFileSync(await (await download).path(), 'utf8');
  const rows = csv.replace(/^\uFEFF/, '').trim().split(/\r?\n/);
  expect(rows[0]).toBe('step,file,row,column,reason,values');
  expect(rows).toHaveLength(3);
  expect(rows[2]).toContain('ぶどう,x');
});

test('a pipeline can be scheduled, paused and removed', async ({ page }) => {
  await openWith(page, FILTER);
  page.on('dialog', (d) => d.accept());
  await page.locator('.toolbar button', { hasText: 'Schedules' }).click();
  const panel = page.locator('section.schedules');
  await panel.getByRole('button', { name: 'Add schedule' }).click();
  await panel.getByLabel('Name').fill('毎週の売上');
  await panel.getByLabel('Repeat').selectOption('week');
  await panel.getByLabel('Fri').uncheck();
  await panel.getByLabel('Time', { exact: true }).fill('06:30');
  await panel.getByLabel('Must finish by').fill('08:00');
  await panel.getByLabel('Must finish within (minutes)').fill('30');
  await panel.getByRole('button', { name: 'Save schedule' }).click();
  await expect(panel.locator('tbody tr')).toHaveCount(1);
  const row = panel.locator('tbody tr').first();
  await expect(row).toContainText('毎週の売上');
  await expect(row).toContainText('東京の売上');
  await expect(row).toContainText('Mon Tue Wed Thu 06:30');
  await expect(row.locator('td.mono')).not.toHaveText('Off');
  await expect(row).toContainText('Finish by 08:00');
  await row.getByRole('checkbox').uncheck();
  await expect(row.locator('td.mono')).toHaveText('Off');
  // Turning it off keeps the time limits.
  await expect(row).toContainText('Finish within 30 min');
  await row.getByRole('button', { name: 'Delete' }).click();
  await expect(panel).toContainText('No schedules yet');
});

test('a schedule can run at several times or repeat within hours', async ({ page }) => {
  await openWith(page, FILTER);
  page.on('dialog', (d) => d.accept());
  await page.locator('.toolbar button', { hasText: 'Schedules' }).click();
  const panel = page.locator('section.schedules');
  await panel.getByRole('button', { name: 'Add schedule' }).click();
  await panel.getByLabel('Name').fill('営業時間');
  await panel.getByLabel('Time', { exact: true }).fill('09:00');
  await panel.getByRole('button', { name: 'Add a time' }).click();
  await panel.getByLabel('Time 2', { exact: true }).fill('17:30');
  await panel.getByRole('button', { name: 'Save schedule' }).click();
  const row = panel.locator('tbody tr').first();
  await expect(row).toContainText('every day 09:00, 17:30');

  await row.getByRole('button', { name: 'Edit' }).click();
  await panel.getByLabel('Times of day').selectOption('between');
  await panel.getByLabel('From', { exact: true }).fill('22:00');
  await panel.getByLabel('Until', { exact: true }).fill('02:00');
  await panel.getByLabel('Interval', { exact: true }).fill('2');
  await panel.getByRole('button', { name: 'Save schedule' }).click();
  await expect(row).toContainText('every day 22:00–02:00 next day every 2 h');

  await row.getByRole('button', { name: 'Edit' }).click();
  await expect(panel.getByLabel('From', { exact: true })).toHaveValue('22:00');
  await expect(panel.getByLabel('Unit')).toHaveValue('hours');
  await panel.getByRole('button', { name: 'Cancel' }).click();
  await row.getByRole('button', { name: 'Delete' }).click();
  await expect(panel).toContainText('No schedules yet');
});

test('a schedule can be monthly by weekday or a cron expression', async ({ page }) => {
  await openWith(page, FILTER);
  page.on('dialog', (d) => d.accept());
  await page.locator('.toolbar button', { hasText: 'Schedules' }).click();
  const panel = page.locator('section.schedules');
  await panel.getByRole('button', { name: 'Add schedule' }).click();
  await panel.getByLabel('Name').fill('締め処理');
  await panel.getByLabel('Repeat').selectOption('month');
  await panel.getByLabel('Choose days by').selectOption('weekday');
  await panel.getByLabel(/^Week(?!day)/).selectOption('-1');
  await panel.getByLabel(/^Weekday/).selectOption('5');
  await expect(panel.locator('.next li')).toHaveCount(5);
  await expect(panel.locator('.next')).toContainText('last Fri of each month 07:00');

  // The same as a cron expression.
  await panel.getByLabel('Repeat').selectOption('cron');
  const expr = panel.getByLabel('Cron expression (minute');
  await expect(expr).toHaveValue('0 7 * * 5L');
  await expr.fill('0 25 * * *');
  await expect(panel.locator('.next')).toContainText('The hour part “25” is not valid');
  await panel.getByRole('button', { name: 'weekdays at 9' }).click();
  await expect(expr).toHaveValue('0 9 * * 1-5');
  await expect(panel.locator('.next li')).toHaveCount(5);
  await panel.getByRole('button', { name: 'Save schedule' }).click();
  const row = panel.locator('tbody tr').first();
  await expect(row).toContainText('cron 0 9 * * 1-5');
  await row.getByRole('button', { name: 'Edit' }).click();
  await expect(expr).toHaveValue('0 9 * * 1-5');
  await panel.getByRole('button', { name: 'Cancel' }).click();
  await row.getByRole('button', { name: 'Delete' }).click();
  await expect(panel).toContainText('No schedules yet');
});

test('a connection saved in one pipeline can be used in another', async ({ page }) => {
  await openWith(page, FILTER);
  page.on('dialog', (d) => d.accept());
  await page.getByRole('button', { name: 'Add connection' }).click();
  const insp = page.locator('.inspector');
  await insp.getByRole('textbox', { name: /^Name/ }).fill('SHARED');
  await insp.getByLabel('Save for other pipelines').check();
  // No credential store here (hoppin serve --no-keychain): the password
  // can only come from an environment variable.
  await expect(insp.getByLabel("Keep the password in this computer's credential store")).toBeDisabled();
  await expect(insp).toContainText('environment variable SHARED_PASSWORD');
  await insp.getByLabel('Host').fill('db.example');
  await insp.getByRole('textbox', { name: 'Database name' }).fill('売上');
  await insp.getByLabel('User').fill('app');
  await insp.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(insp.getByRole('button', { name: 'Remove from saved connections' })).toBeVisible();

  // Another pipeline picks it from the saved connections.
  await openWith(page, { ...FILTER, name: '別のパイプライン' });
  await page.getByLabel('Use a saved connection').selectOption('SHARED');
  await expect(page.locator('.inspector').getByRole('textbox', { name: /^Name/ })).toHaveValue('SHARED');
  await toml(page);
  await expect(page.locator('pre.toml')).toContainText('SHARED_URL = "postgres://app@db.example/%E5%A3%B2%E4%B8%8A"');
  await page.getByRole('button', { name: 'Remove from saved connections' }).click();
  await expect(page.getByLabel('Use a saved connection')).toHaveCount(0);
});

test('a failed workflow resumes from the action that failed', async ({ page }) => {
  await openWith(page, {
    kind: 'workflow',
    name: '月次',
    description: null,
    parameters: [],
    steps: [
      { name: '準備', type: 'log', fields: [field('text', '"開始"')] },
      { name: '確認', type: 'file-exists', fields: [field('file', '"再開用.csv"')] },
      { name: '完了', type: 'log', fields: [field('text', '"終了"')] },
    ],
    hops: [
      { from: '準備', to: '確認', when: 'success' },
      { from: '確認', to: '完了', when: 'success' },
    ],
    layout: {},
  });
  page.on('dialog', (d) => d.accept());
  await pressRun(page);
  const resume = page.getByRole('button', { name: 'Resume from 確認' });
  await expect(resume).toBeVisible();
  writeFileSync(join(WORK, '再開用.csv'), 'a\n1\n');
  await resume.click();
  await page.getByRole('dialog').getByRole('button', { name: 'Run', exact: true }).click();
  await expect(page.locator('.banner.ok')).toContainText('2 actions ran');
});

test('every template starts a valid definition', async ({ page }) => {
  await openWith(page, null);
  page.on('dialog', (d) => d.accept());
  const names = [
    'Clean a CSV file',
    'Load Excel into a database',
    'Monthly totals by store',
    'Join two files',
    'Copy a table between databases',
    'Monthly run with failure notice',
  ];
  for (const name of names) {
    await page.locator('.menu-wrap > .btn').click();
    await page.locator('.menu button', { hasText: name }).click();
    // Every one after the first replaces the one before, after asking.
    if (name !== names[0]) await page.getByRole('dialog').getByRole('button', { name: 'Discard and continue' }).click();
    await expect(page.locator('h1')).toHaveText(name);
    await expect(page.locator('.status')).toHaveAttribute('data-state', 'ok');
  }
});

test('pipelines in the folder can be searched and opened', async ({ page }) => {
  mkdirSync(join(WORK, '月次'), { recursive: true });
  writeFileSync(
    join(WORK, '月次', '大阪の売上.hoppin.toml'),
    `name = "大阪の売上"\ndescription = "店舗別の集計"\n\n[[steps]]\nname = "読込"\ntype = "csv-input"\nfile = "売上.csv"\n\n[[steps]]\nname = "大阪"\ntype = "filter"\ncondition = "店舗 = '大阪'"\n\n[[steps]]\nname = "出力"\ntype = "csv-output"\nfile = "大阪.csv"\n`,
  );
  await openWith(page, null);
  await page.locator('.toolbar button', { hasText: 'Find' }).click();
  const panel = page.locator('section.find');
  await expect(panel.locator('tbody tr', { hasText: '大阪の売上' })).toBeVisible();
  await panel.getByRole('searchbox').fill('集計 filter');
  await expect(panel.locator('tbody tr')).toHaveCount(1);
  await panel.getByRole('searchbox').fill('札幌');
  await expect(panel).toContainText('Nothing matches');
  await panel.getByRole('searchbox').fill('大阪');
  await panel.locator('tbody tr').first().getByRole('button', { name: 'Open' }).click();
  await expect(page.locator('h1')).toHaveText('大阪の売上');
  await expect(page.locator('.node[data-name="大阪"]')).toBeVisible();
});

test('the step list can be searched with full-width letters', async ({ page }) => {
  await openWith(page, null);
  await page.evaluate(() => localStorage.setItem('hoppin.locale', 'ja'));
  await page.reload();
  const palette = page.locator('nav.palette');
  await palette.getByRole('searchbox').fill('ＣＳＶ');
  await expect(palette.locator('li button')).toHaveText(['CSV 入力', 'CSV フィールド対応', 'CSV 出力']);
  await palette.getByRole('searchbox').fill('');
  await expect(palette.locator('li button').first()).toHaveText('CSV 入力');
});

test('a data grid is an input that can be run', async ({ page }) => {
  await openWith(page, {
    kind: 'pipeline',
    name: '固定値',
    description: null,
    parameters: [],
    steps: [
      {
        name: '表',
        type: 'data-grid',
        fields: [field('columns', '["店舗", "金額"]'), field('rows', '[["東京", "100"], ["大阪", "200"]]')],
      },
      { name: '出力', type: 'csv-output', fields: [field('file', '"固定値.csv"')] },
    ],
    hops: [{ from: '表', to: '出力', when: 'rows' }],
    layout: {},
  });
  await expect(page.locator('.palette li button', { hasText: 'Data grid' })).toBeVisible();
  page.on('dialog', (d) => d.accept());
  await pressRun(page);
  await expect(page.locator('.banner.ok')).toContainText('wrote 2');
  expect(readFileSync(join(WORK, '固定値.csv'), 'utf8')).toContain('東京');
});

test('pipeline tests in the folder run and show what differs', async ({ page }) => {
  const dir = join(WORK, '検証');
  mkdirSync(dir, { recursive: true });
  writeFileSync(
    join(dir, '東京.hoppin.toml'),
    `name = "東京だけ"\n\n[[steps]]\nname = "読込"\ntype = "csv-input"\nfile = "../売上.csv"\n\n[[steps]]\nname = "東京"\ntype = "filter"\ncondition = "店舗 = '東京'"\n\n[[steps]]\nname = "出力"\ntype = "csv-output"\nfile = "東京.csv"\n`,
  );
  writeFileSync(join(dir, '入力.csv'), '店舗,商品,金額\n東京,なし,10\n大阪,もも,20\n');
  writeFileSync(join(dir, '期待.csv'), '店舗,商品,金額\n東京,なし,10\n');
  writeFileSync(join(dir, '誤り.csv'), '店舗,商品,金額\n東京,なし,11\n');
  const testFile = (name: string, want: string) =>
    `name = "${name}"\npipeline = "東京.hoppin.toml"\n\n[[input]]\nstep = "読込"\nfile = "入力.csv"\n\n[[expect]]\nstep = "出力"\nfile = "${want}"\n`;
  writeFileSync(join(dir, 'a.test.toml'), testFile('東京の行だけ残る', '期待.csv'));
  writeFileSync(join(dir, 'b.test.toml'), testFile('金額が違う', '誤り.csv'));
  await openWith(page, null);
  await page.locator('.more-menu > summary').click();
  await page.locator('.toolbar button', { hasText: 'Tests' }).click();
  const panel = page.locator('section.tests');
  await expect(panel.locator('tbody tr')).toHaveCount(2);
  await panel.getByRole('button', { name: 'Run all' }).click();
  await expect(panel.locator('tbody tr', { hasText: '東京の行だけ残る' })).toContainText('Passed');
  const bad = panel.locator('tbody tr', { hasText: '金額が違う' });
  await expect(bad).toContainText('differences');
  await expect(bad.locator('.failures li').first()).toBeVisible();
  await expect(panel).toContainText('1 passed · 1 failed');
  await panel.locator('tbody tr').first().getByRole('button', { name: '東京.hoppin.toml' }).click();
  await expect(page.locator('h1')).toHaveText('東京だけ');
});

test('a run that wrote some outputs says which, and a rerun recovers it', async ({ page }) => {
  const dir = join(WORK, '部分');
  mkdirSync(dir, { recursive: true });
  const a = new DatabaseSync(join(dir, 'a.db'));
  a.exec('CREATE TABLE a (id INTEGER PRIMARY KEY, shop INTEGER)');
  a.close();
  const b = new DatabaseSync(join(dir, 'b.db'));
  b.exec(
    'CREATE TABLE shops (id INTEGER PRIMARY KEY); INSERT INTO shops VALUES (1); ' +
      'CREATE TABLE b (id INTEGER PRIMARY KEY, shop INTEGER REFERENCES shops(id) DEFERRABLE INITIALLY DEFERRED)',
  );
  b.close();
  writeFileSync(join(dir, 'in.csv'), 'id,shop\n1,1\n2,2\n');
  const out = (name: string, db: string) => ({
    name,
    type: 'db-output',
    fields: [
      field('url', `'sqlite://${join(dir, db)}'`),
      field('table', `"${name.toLowerCase()}"`),
      field('mode', '"upsert"'),
    ],
  });
  await openWith(page, {
    kind: 'pipeline',
    name: '二つのDB',
    description: null,
    parameters: [],
    steps: [{ name: '入力', type: 'csv-input', fields: [field('file', '"部分/in.csv"')] }, out('A', 'a.db'), out('B', 'b.db')],
    hops: [
      { from: '入力', to: 'A', when: 'rows' },
      { from: '入力', to: 'B', when: 'rows' },
    ],
    layout: { 入力: [40, 40], A: [280, 40], B: [280, 160] },
  });
  page.on('dialog', (d) => d.accept());
  await pressRun(page);
  const state = page.locator('.run-state');
  await expect(state).toHaveAttribute('data-state', 'partial');
  await expect(state).toContainText('Partly written');
  await expect(state.locator('li[data-state="written"]')).toContainText('A');
  await expect(state.locator('li[data-state="rolled-back"]')).toContainText('B');

  const fix = new DatabaseSync(join(dir, 'b.db'));
  fix.exec('INSERT INTO shops VALUES (2)');
  fix.close();
  await page.locator('.retry').getByRole('button', { name: 'Run again' }).click();
  await page.getByRole('dialog').getByRole('button', { name: 'Run', exact: true }).click();
  await expect(page.locator('.banner.ok')).toBeVisible();
  await page.locator('.toolbar button', { hasText: 'History' }).click();
  const row = page.locator('section.history tbody tr', { hasText: 'Partly written' }).first();
  await expect(row).toContainText(/Recovered by #\d+/);
  await expect(row).toContainText('A: written · B: rolled back');
});

test('a step preview can be sorted and filtered', async ({ page }) => {
  await openWith(page, FILTER);
  await page.locator('.node[data-name="売上"]').click();
  await page.locator('.inspector button', { hasText: 'Preview rows' }).click();
  const preview = page.locator('section.preview', { hasText: 'Rows from 売上' });
  await expect(preview.locator('tbody tr')).toHaveCount(4);

  await preview.locator('thead th', { hasText: '金額' }).locator('button.sort').click();
  expect(await preview.locator('tbody tr td:nth-child(4)').allInnerTexts()).toEqual(['500', '800', '1200', '3000']);
  expect(await preview.locator('tbody td.ln').allInnerTexts()).toEqual(['4', '2', '1', '3']);

  await preview.locator('header button', { hasText: 'Filter' }).click();
  await preview.locator('tr.filters input[data-col="1"]').fill('りんご');
  expect(await preview.locator('tbody tr td:nth-child(2)').allInnerTexts()).toEqual(['札幌', '東京']);
  await expect(preview.locator('.foot')).toContainText('2 of 4 shown match');
});


test('maps expressions from input columns and refreshes the live preview', async ({ page }) => {
  const pipeline = structuredClone(FILTER);
  pipeline.steps[1] = { name: '東京', type: 'calc', fields: [field('columns', '{ "初期" = "店舗" }')] };
  await openWith(page, pipeline);
  await page.locator('.node[data-name="東京"]').click();
  const editor = page.locator('section[aria-label="Expressions"]');
  await expect(editor).toBeVisible();
  await editor.getByRole('button', { name: 'Read columns from 売上' }).click();
  await expect(editor.getByRole('button', { name: /商品/ })).toBeVisible();
  await editor.getByLabel('New output column').fill('装飾');
  await editor.getByRole('button', { name: /商品/ }).click();
  await expect(editor.getByLabel('New expression')).toHaveValue('`商品`');
  await editor.getByLabel('New expression').fill("`商品` || '!'");
  await editor.getByRole('button', { name: 'Add', exact: true }).click();
  await expect(editor.getByLabel('Expression: 装飾')).toHaveValue("`商品` || '!'");
  await editor.getByLabel('New output column').fill('装飾');
  await editor.getByLabel('New expression').fill('1');
  await editor.getByRole('button', { name: 'Add', exact: true }).click();
  await expect(editor.getByRole('alert')).toContainText('unique output name');
  await editor.getByLabel('New output column').fill('店舗コピー');
  await editor.getByLabel('New expression').fill('');
  await editor.getByRole('button', { name: /店舗/ }).dragTo(editor.getByLabel('New expression'));
  await expect(editor.getByLabel('New expression')).toHaveValue('`店舗`');
  await editor.getByRole('button', { name: 'Add', exact: true }).click();
  await expect(editor.getByLabel('Expression: 店舗コピー')).toHaveValue('`店舗`');
  await editor.getByLabel('Output column: 店舗コピー').fill('装飾');
  await editor.getByLabel('Output column: 店舗コピー').press('Tab');
  await expect(editor.getByLabel('Output column: 店舗コピー')).toHaveValue('店舗コピー');
  await editor.getByLabel('Convert using: 店舗コピー').selectOption('to_text');
  await expect(editor.getByLabel('Expression: 店舗コピー')).toHaveValue('to_text(`店舗`)');
  await editor.getByLabel('Update preview after changes').check();
  await expect(editor.locator('.preview-table')).toContainText('りんご!');
  await editor.getByLabel('Expression: 装飾').fill("`商品` || '?'");
  await editor.getByLabel('Expression: 装飾').press('Tab');
  await expect(editor.locator('.preview-table')).toContainText('りんご?');
  await expect(editor.locator('.preview-table')).not.toContainText('りんご!');
});

test('a slow old expression preview does not replace newer rows', async ({ page }) => {
  const pipeline = structuredClone(FILTER);
  pipeline.steps[1] = { name: '東京', type: 'calc', fields: [field('columns', `{ "status" = "'old'" }`)] };
  await openWith(page, pipeline);
  await page.locator('.node[data-name="東京"]').click();
  const editor = page.locator('section[aria-label="Expressions"]');
  let release!: () => void;
  let received!: () => void;
  let finished!: () => void;
  const gate = new Promise<void>((resolve) => (release = resolve));
  const firstReceived = new Promise<void>((resolve) => (received = resolve));
  const firstFinished = new Promise<void>((resolve) => (finished = resolve));
  let calls = 0;
  await page.route('**/api/pipeline/preview', async (route) => {
    if (++calls === 1) {
      const response = await route.fetch();
      received();
      await gate;
      await route.fulfill({ response });
      finished();
    } else {
      await route.continue();
    }
  });
  try {
    await editor.getByLabel('Update preview after changes').check();
    await firstReceived;
    await editor.getByLabel('Expression: status').fill("'new'");
    await editor.getByLabel('Expression: status').press('Tab');
    await expect(editor.locator('.preview-table')).toContainText('new');
    release();
    await firstFinished;
    await expect(editor.locator('.preview-table')).toContainText('new');
    await expect(editor.locator('.preview-table')).not.toContainText('old');
  } finally {
    release();
  }
});

test('expression mapping remains usable at a narrow viewport', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  const pipeline = structuredClone(FILTER);
  pipeline.steps[1] = { name: '東京', type: 'calc', fields: [field('columns', `{ "表示" = "商品" }`)] };
  await openWith(page, pipeline);
  await page.locator('.node[data-name="東京"]').click();
  const editor = page.locator('section[aria-label="Expressions"]');
  await expect(editor).toBeVisible();
  await editor.getByLabel('New output column').fill('コピー');
  await editor.getByLabel('New expression').fill('店舗');
  await editor.getByRole('button', { name: 'Add', exact: true }).click();
  await expect(editor.getByLabel('Expression: コピー')).toHaveValue('店舗');
  const width = await editor.evaluate((node) => ({ width: node.getBoundingClientRect().width, screen: window.innerWidth }));
  expect(width.width).toBeLessThanOrEqual(width.screen);
});

test('builds NULL and conditional expressions and previews their results', async ({ page }) => {
  const pipeline = structuredClone(FILTER);
  pipeline.steps[1] = { name: '東京', type: 'calc', fields: [field('columns', `{ "missing" = "null", "region" = "'yes'" }`)] };
  await openWith(page, pipeline);
  await page.locator('.node[data-name="東京"]').click();
  const editor = page.locator('section[aria-label="Expressions"]');
  const nullRow = editor.locator('tr', { has: page.getByLabel('Expression: missing', { exact: true }) });
  await nullRow.getByText('NULL and conditions').click();
  await nullRow.getByLabel('missing: Alternative expression').fill("'fallback'");
  await nullRow.getByRole('button', { name: 'Fill NULL with alternative' }).click();
  await expect(editor.getByLabel('Expression: missing')).toHaveValue("coalesce((null), ('fallback'))");
  const branchRow = editor.locator('tr', { has: page.getByLabel('Expression: region', { exact: true }) });
  await branchRow.getByText('NULL and conditions').click();
  await branchRow.getByLabel('region: Alternative expression').fill("'no'");
  await branchRow.getByLabel('region: Condition expression').fill("`店舗` = '東京'");
  await branchRow.getByRole('button', { name: 'Use current expression when true' }).click();
  await editor.getByLabel('Update preview after changes').check();
  await expect(editor.locator('.preview-table')).toContainText('fallback');
  await expect(editor.locator('.preview-table')).toContainText('yes');
  await expect(editor.locator('.preview-table')).toContainText('no');
  await nullRow.getByRole('button', { name: 'Remove: missing' }).click();
  await expect(branchRow.getByLabel('region: Alternative expression')).toHaveValue("'no'");
});

test('edits join keys beside downstream expressions and previews joined rows', async ({ page }) => {
  writeFileSync(join(WORK, 'regions.csv'), '店,地域\n東京,関東\n大阪,関西\n札幌,北海道\n');
  const p = {
    kind: 'pipeline', name: 'join mapping', description: null, parameters: [],
    steps: [
      { name: 'sales', type: 'csv-input', fields: [field('file', '"売上.csv"')] },
      { name: 'regions', type: 'csv-input', fields: [field('file', '"regions.csv"')] },
      { name: 'join', type: 'join', fields: [field('left', '"sales"'), field('right', '"regions"'), field('keys', '["店舗"]'), field('right-keys', '["店"]'), field('how', '"left"')] },
      { name: 'calc', type: 'calc', fields: [field('columns', `{ "mapped" = "地域" }`)] },
      { name: 'out', type: 'csv-output', fields: [field('file', '"out.csv"')] },
    ],
    hops: [{from:'sales',to:'join',when:'rows'}, {from:'regions',to:'join',when:'rows'}, {from:'join',to:'calc',when:'rows'}, {from:'calc',to:'out',when:'rows'}],
    layout: { sales:[40,40], regions:[40,160], join:[280,40], calc:[520,40], out:[760,40] },
  };
  await openWith(page, p);
  await page.locator('.node[data-name="calc"]').click();
  const joinEditor = page.locator('section[aria-label="Join and lookup: join"]');
  await joinEditor.getByRole('button', { name: 'Remove: 店舗' }).click();
  await joinEditor.getByLabel('Main / left column').fill('店舗');
  await joinEditor.getByLabel('Reference / right column').fill('店');
  await joinEditor.getByRole('button', { name: 'Add', exact: true }).click();
  const editor = page.locator('section[aria-label="Expressions"]');
  await editor.getByLabel('Update preview after changes').check();
  await expect(editor.locator('.preview-table')).toContainText('関東');
  await expect(editor.locator('.preview-table')).toContainText('関西');
  await expect(editor.locator('.preview-table')).toContainText('北海道');
  await expect.poll(() => toml(page)).toContain('right-keys = ["店"]');
});

test('edits lookup keys and selected values beside expressions', async ({ page }) => {
  writeFileSync(join(WORK, 'regions.csv'), '店,地域\n東京,関東\n大阪,関西\n札幌,北海道\n');
  const p = {
    kind: 'pipeline', name: 'lookup mapping', description: null, parameters: [],
    steps: [
      { name: 'sales', type: 'csv-input', fields: [field('file', '"売上.csv"')] },
      { name: 'regions', type: 'csv-input', fields: [field('file', '"regions.csv"')] },
      { name: 'lookup', type: 'lookup', fields: [field('from', '"regions"'), field('keys', '{ "店舗" = "店" }'), field('values', '{ "地域" = "参照地域" }')] },
      { name: 'calc', type: 'calc', fields: [field('columns', `{ "mapped" = "参照地域" }`)] },
      { name: 'out', type: 'csv-output', fields: [field('file', '"out.csv"')] },
    ],
    hops: [{from:'sales',to:'lookup',when:'rows'}, {from:'regions',to:'lookup',when:'rows'}, {from:'lookup',to:'calc',when:'rows'}, {from:'calc',to:'out',when:'rows'}],
    layout: { sales:[40,40], regions:[40,160], lookup:[280,40], calc:[520,40], out:[760,40] },
  };
  await openWith(page, p);
  await page.locator('.node[data-name="calc"]').click();
  const lookup = page.locator('section[aria-label="Join and lookup: lookup"]');
  await lookup.getByRole('button', { name: 'Remove: 地域' }).click();
  await lookup.getByLabel('Reference value').fill('地域');
  await lookup.getByLabel('Output name').fill('参照地域');
  await lookup.getByRole('button', { name: 'Add', exact: true }).last().click();
  const editor = page.locator('section[aria-label="Expressions"]');
  await editor.getByLabel('Update preview after changes').check();
  await expect(editor.locator('.preview-table')).toContainText('関東');
  await expect(editor.locator('.preview-table')).toContainText('関西');
});
