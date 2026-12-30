import { expect, test } from '@playwright/test';

const transform = (name: string, type: string, x: number) =>
  `<transform><name>${name}</name><type>${type}</type><GUI><xloc>${x}</xloc><yloc>80</yloc></GUI></transform>`;

test('a Hop file with a step that cannot be converted opens as a marked drawing', async ({ page }) => {
  await page.goto('/#pipeline');
  await page.evaluate(() => {
    localStorage.setItem('hoppin.locale', 'en');
    localStorage.removeItem('hoppin.pipeline');
  });
  await page.reload();
  const xml = `<pipeline><info><name>draft</name></info>
    <order><hop><from>a</from><to>b</to><enabled>Y</enabled></hop></order>
    ${transform('a', 'NoSuchThing', 50)}${transform('b', 'Dummy', 140)}</pipeline>`;
  await page.locator('input[type=file]').setInputFiles({ name: 'draft.hpl', mimeType: 'application/xml', buffer: Buffer.from(xml) });
  const todo = page.locator('.node.todo[data-name=a]');
  await expect(todo).toContainText('Not converted');
  await expect(page.getByText('this is a drawing to look at')).toBeVisible();
  // 180 px apart in Hop's drawing, so the wider cards here are spread apart.
  const [first, second] = [await todo.boundingBox(), await page.locator('.node[data-name=b]').boundingBox()];
  expect(second!.x).toBeGreaterThan(first!.x + first!.width - 1);
  await todo.click();
  await expect(page.getByText('Why it was not converted:')).toBeVisible();
});
