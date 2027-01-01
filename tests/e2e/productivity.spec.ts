import { expect, test, type Page } from '@playwright/test';
import { mountFixture } from './mvpFixture';

async function orders(page: Page) {
  await page.getByRole('treeitem', { name: 'Local PostgreSQL', exact: true }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'public', exact: true }).press('ArrowRight');
  return page.getByRole('treeitem', { name: 'orders', exact: true });
}

test('G02 G04 G05 stage a range, amend it in Record and undo the next batch', async ({ page }) => {
  await mountFixture(page, { dataTools: true });
  await (await orders(page)).press('Enter');
  const grid = page.getByRole('grid', { name: 'Table data grid' });
  await grid.getByRole('gridcell', { name: 'Sài Gòn', exact: true }).click();
  await grid.evaluate(element => {
    const transfer = new DataTransfer();
    transfer.setData('text/plain', 'Đà Nẵng\t8');
    element.dispatchEvent(new ClipboardEvent('paste', { clipboardData: transfer, bubbles: true, cancelable: true }));
  });
  let dialog = page.getByRole('dialog', { name: 'Review pasted cells' });
  await expect(dialog).toContainText('1 rows × 2 columns');
  await dialog.getByRole('button', { name: 'Stage range' }).click();
  await expect(grid.getByRole('gridcell', { name: 'Đà Nẵng', exact: true })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Review 1 change' })).toBeEnabled();

  await grid.getByRole('gridcell', { name: 'Đà Nẵng', exact: true }).click();
  await grid.press('Shift+ArrowRight');
  await expect(page.getByLabel('Selection statistics')).toContainText('SUM 8');

  await page.getByRole('button', { name: 'Record', exact: true }).click();
  const record = page.getByRole('region', { name: 'Record view' });
  await record.getByRole('button', { name: 'Edit customer', exact: true }).click();
  dialog = page.getByRole('dialog', { name: 'Edit customer' });
  await dialog.getByRole('textbox', { name: 'Value' }).fill('Hải Phòng');
  await dialog.getByRole('button', { name: 'Stage change' }).click();
  await expect(record).toContainText('Hải Phòng');
  await expect(page.getByRole('button', { name: 'Review 1 change' })).toBeEnabled();
  await page.getByRole('button', { name: 'Grid', exact: true }).click();
  await expect(grid.getByRole('gridcell', { name: 'Hải Phòng', exact: true })).toBeVisible();
  await grid.getByRole('gridcell', { name: 'Hải Phòng', exact: true }).click();
  await page.locator('summary[aria-label="Edit range"]').click();
  await page.getByRole('button', { name: 'Stage NULL' }).click();
  await page.getByRole('button', { name: 'Stage range' }).click();
  await grid.press('ControlOrMeta+z');
  await expect(grid.getByRole('gridcell', { name: 'Hải Phòng', exact: true })).toBeVisible();
});

test('G01 validates and stages JSON through the inspector', async ({ page }) => {
  await mountFixture(page, { dataTools: true });
  await (await orders(page)).press('Enter');
  const grid = page.getByRole('grid', { name: 'Table data grid' });
  await grid.getByRole('gridcell', { name: 'Sài Gòn', exact: true }).click();
  await grid.press('Enter');
  const inspector = page.getByRole('complementary', { name: 'Cell inspector' });
  await inspector.getByRole('button', { name: 'Edit JSON' }).click();
  const editor = page.getByRole('dialog', { name: 'Edit customer' });
  const input = editor.getByRole('textbox', { name: 'JSON value' });
  await input.fill('{"x":}');
  await editor.getByRole('button', { name: 'Stage change' }).click();
  await expect(editor.getByRole('status')).toHaveText('Invalid JSON at line 1, column 6.');
  await input.fill('{"x":9007199254740993}');
  await editor.getByRole('button', { name: 'Format JSON' }).click();
  await expect(input).toHaveValue('{\n  "x": 9007199254740993\n}');
  await editor.getByRole('button', { name: 'Stage change' }).click();
  await inspector.getByRole('button', { name: 'View JSON tree' }).click();
  await expect(inspector).toContainText('9007199254740993');
  await expect(page.getByRole('button', { name: 'Review 1 change' })).toBeEnabled();
});

test('G03 G06 open a SQL draft from a favorite after restarting', async ({ page }) => {
  await mountFixture(page, { dataTools: true });
  const row = await orders(page);
  await row.press('Shift+F10');
  await page.getByRole('button', { name: 'Add favorite', exact: true }).click();
  await expect(page.getByRole('treeitem', { name: 'public.orders', exact: true })).toBeVisible();
  await page.reload();
  await page.getByRole('treeitem', { name: 'Local PostgreSQL', exact: true }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'public.orders', exact: true }).press('Enter');
  await expect(page.getByRole('grid', { name: 'Table data grid' })).toBeVisible();
  await page.getByRole('button', { name: 'Generate SQL', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Generate SQL' });
  await dialog.getByLabel('SQL template').selectOption('delete');
  await dialog.getByRole('checkbox', { name: 'Use selected row for key parameters' }).check();
  await dialog.getByRole('button', { name: 'Preview', exact: true }).click();
  await expect(dialog.getByLabel('Generated SQL')).toContainText('WHERE "n" = :rq_key_num_1');
  await dialog.getByRole('button', { name: 'Open SQL draft' }).click();
  await expect(page.getByRole('tab', { name: /SQL draft · orders/ })).toBeVisible();
  const requests = () => page.evaluate(() => (window as unknown as { __rowquillFixture: { queryRequests: unknown[] } }).__rowquillFixture.queryRequests);
  expect(await requests()).toEqual([]);
  await page.getByRole('button', { name: /^Run / }).click();
  await expect(page.getByRole('textbox', { name: ':rq_key_num_1', exact: true })).toHaveValue('9223372036854775807');
  expect(await requests()).toEqual([]);
  await page.getByRole('dialog', { name: 'Query parameters' }).getByRole('button', { name: 'Cancel', exact: true }).click();
  await expect.poll(() => page.evaluate(() => localStorage.getItem('rowquill.fixture.workspace'))).toContain(':rq_key_num_1');
  await page.reload();
  await page.getByRole('button', { name: /^Run / }).click();
  await expect(page.getByRole('textbox', { name: ':rq_key_num_1', exact: true })).toHaveValue('');
  await expect(page.getByRole('button', { name: 'Continue', exact: true })).toBeDisabled();
});

test('G04 keeps a Record on the same source row while a sorted batch arrives', async ({ page }) => {
  await mountFixture(page, { multipleResults: true });
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  await page.evaluate(() => (window as unknown as { __rowquillFixture: { holdNextResult(): void } }).__rowquillFixture.holdNextResult());
  await page.getByRole('button', { name: /^Run / }).click();
  const grid = page.getByRole('grid', { name: 'Query result grid' });
  await expect(grid.getByRole('gridcell', { name: '1', exact: true })).toBeVisible();
  const column = grid.getByRole('columnheader', { name: 'n', exact: true });
  await column.click();
  await column.click();
  await page.getByRole('button', { name: 'Record', exact: true }).click();
  const record = page.getByRole('region', { name: 'Record view' });
  await expect(record.locator('code').first()).toHaveText('1');
  await page.evaluate(() => (window as unknown as { __rowquillFixture: { releaseResult(): void } }).__rowquillFixture.releaseResult());
  await expect(record.getByText('30 / 30', { exact: true })).toBeVisible();
  await expect(record.locator('code').first()).toHaveText('1');
});
