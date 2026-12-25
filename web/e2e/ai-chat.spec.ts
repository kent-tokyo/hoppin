import { expect, test } from '@playwright/test';

test('sets a key, asks for a change, applies it and undoes it', async ({ page }) => {
  await page.goto('/#/settings');
  await page.evaluate(() => {
    localStorage.setItem('hoppin.locale', 'en');
    localStorage.setItem(
      'hoppin.pipeline',
      JSON.stringify({
        kind: 'pipeline',
        name: 'Sales',
        description: null,
        parameters: [],
        steps: [
          { name: 'Read', type: 'csv-input', fields: [{ key: 'file', value: '"売上.csv"' }] },
          { name: 'Write', type: 'csv-output', fields: [{ key: 'file', value: '"out.csv"' }] },
        ],
        hops: [{ from: 'Read', to: 'Write', when: 'rows' }],
        layout: { Read: [40, 40], Write: [300, 40] },
      }),
    );
  });
  await page.reload();
  const claude = page.getByRole('form', { name: 'Claude (Anthropic)' });
  await expect(claude).toContainText('No key');
  await claude.getByLabel('API key').fill('sk-ant-test');
  await claude.getByRole('button', { name: 'Save' }).click();
  await expect(claude).toContainText('Key kept until hoppin serve stops');
  await claude.getByRole('button', { name: 'Test' }).click();
  await expect(claude).toContainText('The key works (1 models).');

  await page.goto('/#pipeline');
  await page.getByRole('button', { name: 'AI chat' }).click();
  const chat = page.getByRole('complementary', { name: 'AI chat' });
  await expect(chat.getByLabel('Model')).toHaveValue('claude-opus-5-6');
  await chat.getByLabel('Message').fill('Rename the output file to ai.csv');
  await chat.getByRole('button', { name: 'Send' }).click();
  await expect(chat).toContainText('出力先を変えました。');
  const proposal = chat.getByRole('region', { name: 'Proposed change' });
  await expect(proposal.locator('.added').filter({ hasText: 'ai.csv' })).toBeVisible();
  await proposal.getByRole('button', { name: 'Apply' }).click();
  await expect(proposal).toContainText('Applied.');
  const file = () =>
    page.evaluate(() => JSON.parse(localStorage.getItem('hoppin.pipeline')!).steps[1].fields[0].value);
  await expect.poll(file).toBe('"ai.csv"');
  await chat.getByRole('button', { name: 'Close' }).click();
  await page.getByRole('button', { name: 'Undo' }).click();
  await expect.poll(file).toBe('"out.csv"');

  // Leave the server without a key for other tests.
  await page.goto('/#/settings');
  await claude.getByRole('button', { name: 'Remove' }).click();
  await expect(claude).toContainText('No key');
});
