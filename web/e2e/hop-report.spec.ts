import { expect, test } from '@playwright/test';

const diagnostic = {
  files: [
    { path: 'ready.hpl', status: 'ready', status_notes: [], warnings: [], warning_details: [] },
    { path: 'warn.hwf', status: 'ready_with_warnings', status_notes: [], warnings: [], warning_details: [
      { code: 'data_warning', impact: 'data', message: 'Check values' },
      { code: 'style_warning', impact: 'display', message: 'Check canvas' },
    ] },
  ],
  unreadable: [{ path: 'bad.hpl', error: 'Broken XML' }],
};
const upload = (name: string, value: unknown) => ({ name, mimeType: 'application/json', buffer: Buffer.from(JSON.stringify(value)) });

test('shows file and output-test denominators separately, and filters diagnostics', async ({ page }) => {
  await page.goto('/#/hop-report');
  await page.evaluate(() => localStorage.setItem('hoppin.locale', 'en'));
  await page.reload();
  await page.getByLabel('Choose analysis JSON').setInputFiles(upload('report.json', diagnostic));
  const rates = page.getByRole('region', { name: 'Import coverage' });
  await expect(rates).toContainText('66.7%');
  await expect(rates).toContainText('100%');
  await expect(rates).toContainText('33.3%');
  await expect(rates).toContainText('Not measured');
  await page.getByLabel('Choose output-test results JSON').setInputFiles(upload('fixed-output-results.json', {
    total: 3, results: [{ path: 'a', status: 'matched' }, { path: 'b', status: 'failed', output: 'Expected 2, got 1' }, { path: 'c', status: 'not_run', reason: 'Missing input' }],
  }));
  const output = page.getByRole('region', { name: 'Output-test cases' });
  await expect(output).toContainText('33.3%');
  await expect(output).toContainText('50%');
  await expect(output).toContainText('66.7%');
  await output.getByText('c', { exact: true }).click();
  await expect(output.getByText('Missing input')).toBeVisible();
  await output.getByText('b', { exact: true }).click();
  await expect(output.getByText('Expected 2, got 1')).toBeVisible();
  await page.getByLabel('Status').selectOption('unreadable');
  await expect(page.getByText('bad.hpl')).toBeVisible();
  await page.getByText('bad.hpl').click();
  await expect(page.getByText('Broken XML')).toBeVisible();
  await expect(page.getByText('ready.hpl')).toHaveCount(0);
  await page.getByLabel('Choose analysis JSON').setInputFiles(upload('broken.json', { files: [] }));
  await expect(page.getByRole('alert')).toContainText('not a valid');
  await expect(page.getByRole('region', { name: 'Import coverage' })).toHaveCount(0);
});

test('keeps navigation and report usable on a narrow screen', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto('/#inspect');
  await page.evaluate(() => localStorage.setItem('hoppin.locale', 'en'));
  await page.reload();
  await page.locator('.more summary').click();
  await page.getByRole('link', { name: 'Hop migration' }).click();
  await page.getByLabel('Choose analysis JSON').setInputFiles(upload('report.json', diagnostic));
  await expect(page.getByRole('heading', { name: 'Apache Hop migration report' })).toBeVisible();
  await expect(page.getByText('warn.hwf')).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  await page.getByRole('link', { name: 'Check a file' }).click();
  await expect(page).toHaveURL(/#inspect$/);
});

test('paginates large results and resets the page when searching', async ({ page }) => {
  await page.goto('/#/hop-report');
  await page.evaluate(() => localStorage.setItem('hoppin.locale', 'en'));
  await page.reload();
  const files = Array.from({ length: 51 }, (_, i) => ({ path: `pipeline-${String(i).padStart(2, '0')}.hpl`, status: 'ready' }));
  await page.getByLabel('Choose analysis JSON').setInputFiles(upload('large.json', { files, unreadable: [] }));
  await expect(page.getByText('pipeline-50.hpl')).toHaveCount(0);
  await page.getByRole('button', { name: 'Next' }).click();
  await expect(page.getByText('pipeline-50.hpl')).toBeVisible();
  await page.getByLabel('Search paths and details').fill('pipeline-00');
  await expect(page.getByText('pipeline-00.hpl')).toBeVisible();
  await expect(page.getByText('pipeline-50.hpl')).toHaveCount(0);
});

test('opens real pinned Hop analysis and fixed output results when supplied', async ({ page }) => {
  const analysis = process.env.HOPPIN_REAL_HOP_REPORT;
  const output = process.env.HOPPIN_REAL_OUTPUT_REPORT;
  test.skip(!analysis || !output, 'set HOPPIN_REAL_HOP_REPORT and HOPPIN_REAL_OUTPUT_REPORT');
  await page.goto('/#/hop-report');
  await page.evaluate(() => localStorage.setItem('hoppin.locale', 'en'));
  await page.reload();
  await page.getByLabel('Choose analysis JSON').setInputFiles(analysis!);
  const rates = page.getByRole('region', { name: 'Import coverage' });
  await expect(rates).toContainText('1,069 / 2,522');
  await page.getByLabel('Choose output-test results JSON').setInputFiles(output!);
  const cases = page.getByRole('region', { name: 'Output-test cases' });
  await expect(cases).toContainText('84 / 89');
  await expect(cases).toContainText('84 / 84');
});
