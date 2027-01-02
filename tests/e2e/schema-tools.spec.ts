import { expect, test, type Page } from '@playwright/test';
import { mountFixture } from './mvpFixture';

test('M03 previews an explicit rename and blocks an outdated draft', async ({ page }) => {
  await mountFixture(page, { dataTools: true });
  await page.evaluate(() => {
    const host = window as unknown as { __TAURI_INTERNALS__: { invoke(command: string, args: unknown): Promise<unknown> } };
    const invoke = host.__TAURI_INTERNALS__.invoke;
    let generation = 0;
    const sql = 'ALTER TABLE "public"."orders" RENAME COLUMN "customer" TO "customer_name";';
    host.__TAURI_INTERNALS__.invoke = (command, args) => {
      const { request, catalogGeneration } = args as { request?: { table: string; design: { edits: unknown[] } }; catalogGeneration?: string } ?? {};
      if (command === 'preview_table_design') {
        if (request?.table !== 'orders' || JSON.stringify(request.design.edits) !== JSON.stringify([{ kind: 'renameColumn', from: 'customer', to: 'customer_name' }])) {
          throw new Error('Expected an explicit rename on orders.');
        }
        return Promise.resolve({ sql, changes: [{ before: 'customer text', after: 'customer_name text' }], manual: [], warnings: [], catalogGeneration: String(++generation) });
      }
      if (command === 'open_table_design_draft') {
        if (catalogGeneration === '1') return Promise.reject({ code: 'table_design_stale', message: 'The schema changed. Reload the catalog and review the design again.' });
        return Promise.resolve(sql);
      }
      return invoke(command, args);
    };
  });

  await page.getByRole('treeitem', { name: 'Local PostgreSQL' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'public' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'orders' }).press('Shift+F10');
  await page.getByRole('button', { name: 'Table designer' }).press('Enter');
  const dialog = page.getByRole('dialog', { name: 'Schema tools' });
  const designer = dialog.getByRole('region', { name: 'Table designer' });
  const stageRename = async () => {
    await designer.getByLabel('Operation').selectOption('renameColumn');
    await designer.getByLabel('Existing column').selectOption('customer');
    await designer.getByLabel('New column name').fill('customer_name');
    await designer.getByRole('button', { name: 'Add change' }).click();
    await designer.getByRole('button', { name: 'Preview table changes' }).click();
    await expect(designer.getByLabel('Table design SQL')).toContainText('RENAME COLUMN');
  };
  await stageRename();
  await designer.getByRole('button', { name: 'Open table design draft' }).click();
  await expect(designer.getByRole('alert')).toContainText('The schema changed');
  await expect(designer.getByRole('button', { name: 'Open table design draft' })).toHaveCount(0);
  await designer.getByRole('button', { name: 'Reload schema' }).click();
  await stageRename();
  await designer.getByRole('button', { name: 'Open table design draft' }).click();
  await expect(dialog).toBeHidden();
  await expect(page.getByRole('tab', { name: /Table design · orders/ })).toBeVisible();
  await expect(page.getByRole('region', { name: 'SQL editor' })).toContainText('RENAME COLUMN');
});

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

test('M01 retains a moved, collapsed card and exports the filtered diagram', async ({ page }) => {
  await mountFixture(page, { dataTools: true, extraLocal: true });
  const open = async () => {
    await page.locator('summary[aria-label="Tools"]').click();
    await page.getByRole('button', { name: 'Schema tools', exact: true }).press('Enter');
    return page.getByRole('dialog', { name: 'Schema tools' });
  };
  const dialog = await open();
  const card = dialog.getByRole('button', { name: 'orders table' });
  await expect(card).toBeVisible();
  const position = () => card.evaluate(element => {
    const style = element.closest('section')!.style;
    return { x: Number.parseInt(style.left, 10), y: Number.parseInt(style.top, 10) };
  });
  const original = await position();
  await card.press('ArrowRight');
  await card.press('ArrowDown');
  const moved = await position();
  expect(moved).toEqual({ x: original.x + 10, y: original.y + 10 });
  await dialog.getByRole('button', { name: 'Collapse table' }).click();
  await dialog.getByRole('button', { name: 'Save layout' }).click();
  await expect(dialog.getByRole('status').filter({ hasText: 'Diagram layout saved.' })).toBeVisible();
  await dialog.getByLabel('Diagram source · Schema').selectOption('staging');
  await expect(card).toBeVisible();
  await card.focus();
  await expect(dialog.getByRole('button', { name: 'Collapse table' })).toBeVisible();
  await dialog.getByLabel('Diagram source · Connection').selectOption({ label: 'Second Local · postgres' });
  await expect(card).toBeVisible();
  expect(await position()).toEqual(original);
  await dialog.getByLabel('Diagram source · Connection').selectOption({ label: 'Local PostgreSQL · postgres' });
  await expect(card).toBeVisible();
  expect(await position()).toEqual(moved);
  await expect(dialog.getByRole('button', { name: 'Expand table' })).toBeVisible();
  await dialog.getByRole('textbox', { name: 'Filter diagram relations' }).fill('orders');
  await dialog.getByRole('button', { name: 'Export SVG' }).click();
  await dialog.getByRole('button', { name: 'Export PNG' }).click();
  await expect.poll(() => page.evaluate(() => (window as unknown as { __rowquillFixture: { diagramExports: { format: string }[] } }).__rowquillFixture.diagramExports.length)).toBe(2);
  const images = await page.evaluate(() => (window as unknown as { __rowquillFixture: { diagramExports: [{ graph: { cards: { name: string; columns: unknown[] }[]; edges: unknown[] } }, { bytes: number[] }] } }).__rowquillFixture.diagramExports);
  expect(images[0].graph.cards).toMatchObject([{ name: 'orders', columns: [] }]);
  expect(images[0].graph.cards).toHaveLength(1);
  expect(images[0].graph.edges).toEqual([]);
  expect(images[1].bytes.slice(0, 8)).toEqual([137, 80, 78, 71, 13, 10, 26, 10]);
});

test('M02 builds from the diagram, blocks an incomplete join and reopens the saved design', async ({ page }) => {
  await mountFixture(page, { dataTools: true });
  const open = async () => {
    await page.locator('summary[aria-label="Tools"]').click();
    await page.getByRole('button', { name: 'Schema tools', exact: true }).press('Enter');
    return page.getByRole('dialog', { name: 'Schema tools' });
  };
  const dialog = await open();
  await dialog.getByRole('button', { name: 'Add to query: orders' }).dragTo(dialog.getByText('Drop a table to build a query'));
  await dialog.getByLabel('Table or view').selectOption({ label: 'customers' });
  await dialog.getByRole('button', { name: 'Add source', exact: true }).click();
  await dialog.getByRole('button', { name: 'Remove join condition' }).click();
  await dialog.getByRole('button', { name: 'Preview SQL' }).click();
  await expect(dialog.getByRole('alert')).toContainText('Each join must connect');
  await expect(dialog.getByRole('button', { name: 'Open query draft' })).toBeDisabled();
  await dialog.getByLabel('Foreign key join').selectOption({ index: 1 });
  await dialog.getByRole('button', { name: 'Add condition' }).first().click();
  await dialog.getByLabel('Parameter value').fill('123');
  await dialog.getByRole('button', { name: 'Preview SQL' }).click();
  await expect(dialog.getByLabel('Generated SQL')).toContainText(':rq_value_1');
  await expect(dialog.getByLabel('Generated SQL')).not.toContainText('123');
  await expect(dialog.getByText(':rq_value_1', { exact: true })).toBeVisible();
  await dialog.getByRole('button', { name: 'Open query draft' }).click();
  await expect(dialog).toBeHidden();
  await expect(page.getByRole('tab', { name: /Query draft · public/ })).toBeVisible();
  await expect(page.getByRole('region', { name: 'SQL editor' })).toContainText('INNER JOIN');
  const reopened = await open();
  await reopened.getByRole('button', { name: 'Visual query builder' }).click();
  await expect(reopened.getByLabel('Source alias').first()).toHaveValue('t1');
  await expect(reopened.getByLabel('Source alias').last()).toHaveValue('t2');
  await expect(reopened.getByLabel('Parameter value')).toHaveValue('');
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
