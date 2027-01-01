import { expect, test, type Page } from '@playwright/test';
import { mountFixture } from './mvpFixture';

test('follows a foreign key and opens an additive migration draft on the selected target', async ({ page }) => {
  await mountFixture(page, { dataTools: true });
  await page.locator('summary[aria-label="Tools"]').click();
  await page.getByRole('button', { name: 'Schema tools' }).press('Enter');
  const dialog = page.getByRole('dialog', { name: 'Schema tools' });
  const diagram = dialog.getByLabel('Entity relationship diagram');
  await expect(diagram.getByRole('button', { name: 'orders table' })).toBeVisible();
  await dialog.getByRole('button', { name: 'customer → customers (n)' }).press('Enter');
  await expect(diagram.getByRole('button', { name: 'customers table' })).toBeFocused();
  await dialog.getByRole('button', { name: 'Compare schemas' }).press('Enter');
  await dialog.getByLabel('Target · Schema').selectOption('staging');
  await dialog.getByRole('button', { name: 'Compare', exact: true }).press('Enter');
  await expect(dialog.getByText('Manual review')).toBeVisible();
  await dialog.getByRole('button', { name: 'Migration preview' }).press('Enter');
  await expect(dialog.getByLabel('Migration SQL')).toHaveText('ALTER TABLE "staging"."orders" ADD COLUMN "customer" text;');
  await dialog.getByRole('button', { name: 'Open migration draft' }).press('Enter');
  await expect(dialog).toBeHidden();
  await expect(page.getByRole('tab', { name: /Migration · staging/ })).toBeVisible();
  await expect(page.getByRole('region', { name: 'SQL editor' })).toContainText('ADD COLUMN');
});

test('compares data, maps an import and reports the full-table export count', async ({ page }) => {
  await mountFixture(page, { dataTools: true });
  await page.getByRole('treeitem', { name: 'Local PostgreSQL' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'public' }).press('ArrowRight');
  const table = page.getByRole('treeitem', { name: 'orders' });
  await table.press('Shift+F10');
  await page.getByRole('button', { name: 'Compare table data' }).press('Enter');
  const compare = page.getByRole('dialog', { name: 'Compare table data' });
  await compare.getByRole('button', { name: 'Compare', exact: true }).press('Enter');
  await expect(compare.getByText('7 Equal')).toBeVisible();
  await compare.getByText('n = 5').click();
  await expect(compare.getByRole('cell', { name: 'Hà Nội' })).toBeVisible();
  await compare.getByRole('button', { name: 'Close' }).press('Escape');
  await expect(table).toBeFocused();
  await table.press('Shift+F10');
  await page.getByRole('button', { name: 'Import data', exact: true }).press('Enter');
  const dialog = page.getByRole('dialog', { name: 'Import data' });
  await dialog.getByRole('button', { name: 'Choose CSV or JSON' }).press('Enter');
  await expect(dialog.getByRole('cell', { name: 'Đà Nẵng' })).toBeVisible();
  await dialog.getByLabel('Map column city').selectOption('customer');
  await dialog.getByRole('button', { name: 'Apply import transaction' }).press('Enter');
  await expect(dialog.getByRole('status')).toHaveText('1 rows imported');
  await dialog.getByRole('button', { name: 'Close' }).press('Escape');
  await table.press('Shift+F10');
  await page.getByRole('button', { name: 'Export full table CSV' }).press('Enter');
  const exportDialog = page.getByRole('dialog', { name: 'Export full table CSV' });
  await exportDialog.getByRole('button', { name: 'Choose CSV destination' }).press('Enter');
  await expect(exportDialog.getByRole('status')).toHaveText('12500 rows exported');
  await exportDialog.getByRole('checkbox', { name: 'Neutralize spreadsheet formulas' }).uncheck();
  await exportDialog.getByRole('checkbox', { name: 'Add a UTF-8 byte order mark for Excel' }).check();
  await exportDialog.getByRole('button', { name: 'Choose CSV destination' }).press('Enter');
  const options = () => page.evaluate(() => (window as unknown as { __rowquillFixture: { tableExports: unknown[] } }).__rowquillFixture.tableExports);
  await expect.poll(options).toEqual([{ neutralize: true, utf8Bom: false }, { neutralize: false, utf8Bom: true }]);
});

async function startSlowExport(page: Page) {
  await mountFixture(page, { dataTools: true, slowExport: true });
  await page.getByRole('treeitem', { name: 'Local PostgreSQL' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'public' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'orders' }).press('Shift+F10');
  await page.getByRole('button', { name: 'Export full table CSV' }).press('Enter');
  const dialog = page.getByRole('dialog', { name: 'Export full table CSV' });
  await dialog.getByRole('button', { name: 'Choose CSV destination' }).press('Enter');
  await expect(dialog.getByRole('button', { name: 'Cancel export' })).toBeVisible();
  return dialog;
}

test('cancels a running export', async ({ page }) => {
  const dialog = await startSlowExport(page);
  await dialog.getByRole('button', { name: 'Cancel export' }).press('Enter');
  await expect(dialog.getByRole('alert')).toHaveText('The export was cancelled.');
  await expect(dialog.getByRole('button', { name: 'Choose CSV destination' })).toBeEnabled();
  await expect(dialog.getByRole('button', { name: 'Cancel export' })).toBeHidden();
});

test('asks before closing the window during an export and cancels it first', async ({ page }) => {
  await startSlowExport(page);
  const close = () => page.evaluate(() => (window as unknown as { __rowquillFixture: { close(): unknown } }).__rowquillFixture.close());
  const closing = () => page.evaluate(() => (window as unknown as { __rowquillFixture: { invocations: string[] } }).__rowquillFixture.invocations
    .filter(command => command === 'cancel_table_export' || command === 'plugin:window|destroy'));
  const questions: string[] = [];
  page.once('dialog', dialog => { questions.push(dialog.message()); void dialog.dismiss(); });
  await close();
  expect(questions).toEqual(['A data tool is still running. Stop it and close RowQuill?']);
  expect(await closing()).toEqual([]);
  page.once('dialog', dialog => void dialog.accept());
  await close();
  await expect.poll(closing).toEqual(['cancel_table_export', 'plugin:window|destroy']);
});
