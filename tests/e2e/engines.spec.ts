import { expect, test } from '@playwright/test';
import { mountFixture } from './mvpFixture';

test('keeps MySQL and SQLite consoles and capabilities separate in one workspace', async ({ page }) => {
  await mountFixture(page, { empty: true });
  await page.getByRole('button', { name: 'New connection' }).first().click();
  const dialog = page.getByRole('dialog', { name: 'New connection' });
  await dialog.getByLabel('Database engine').selectOption('mysql');
  await expect(dialog.getByLabel('Port')).toHaveValue('3306');
  await expect(dialog.getByText('Connect through SSH')).toHaveCount(0);
  await dialog.getByLabel('Database', { exact: true }).fill('sales');
  await dialog.getByLabel('User', { exact: true }).fill('rowquill');
  await dialog.getByRole('button', { name: 'Test connection' }).click();
  await expect(dialog.getByText(/sales · MySQL 8\.4/)).toBeVisible();
  await dialog.getByRole('button', { name: 'Save connection' }).click();
  await expect(dialog).toBeHidden();

  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  const results = page.getByRole('region', { name: 'Query results' });
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText('SELECT 1 AS mysql_result;');
  await editor.press('ControlOrMeta+Enter');
  await expect(results.getByRole('gridcell', { name: '9223372036854775807', exact: true })).toBeVisible();
  await expect(page.getByRole('contentinfo')).toContainText('MySQL');
  await page.getByText('SQL tools', { exact: true }).click();
  await expect(page.getByRole('button', { name: /Inspect SQL/ })).toBeEnabled();
  await expect(page.getByRole('button', { name: /Rename SQL symbol/ })).toHaveCount(0);
  await page.getByRole('button', { name: /Run entire script/ }).click();
  const calls = () => page.evaluate(() => (window as unknown as { __rowquillFixture: { engineCalls: string[] } }).__rowquillFixture.engineCalls);
  await expect.poll(calls).toContain('run script');
  await page.getByText('SQL tools', { exact: true }).click();
  const explain = page.getByRole('button', { name: 'Explain', exact: true });
  const analyze = page.getByRole('button', { name: 'Explain analyze…' });
  await expect(analyze).toBeEnabled();
  await explain.click();
  await expect(page.getByRole('region', { name: 'Execution plan' })).toBeVisible();
  expect((await calls()).at(-1)).toBe('resolve mysql');

  await page.keyboard.press('ControlOrMeta+t');
  await page.getByRole('button', { name: 'New connection' }).click();
  await dialog.getByLabel('Database engine').selectOption('sqlite');
  await expect(dialog.getByLabel('Host')).toHaveCount(0);
  await expect(dialog.getByLabel('Password', { exact: true })).toHaveCount(0);
  await dialog.getByRole('button', { name: 'Choose SQLite file' }).click();
  await expect(dialog.getByLabel('SQLite database file')).toHaveValue('C:\\fixtures\\orders.sqlite');
  await dialog.getByRole('button', { name: 'Save connection' }).click();
  await expect(page.getByRole('contentinfo')).toContainText('SQLite');
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText('SELECT 2 AS sqlite_result;');
  await editor.press('ControlOrMeta+Enter');
  await expect(results.getByRole('gridcell', { name: '9223372036854775807', exact: true })).toBeVisible();
  await page.getByText('SQL tools', { exact: true }).click();
  await expect(analyze).toBeDisabled();
  await explain.click();
  await expect(page.getByRole('region', { name: 'Execution plan' })).toBeVisible();
  await page.getByRole('tab', { name: /Console 1/ }).click();
  await expect(page.getByRole('contentinfo')).toContainText('MySQL');
  await expect(editor).toHaveValue(/mysql_result/);
  await page.getByRole('button', { name: 'Results', exact: true }).click();
  await expect(results.getByRole('gridcell', { name: '9223372036854775807', exact: true })).toBeVisible();

  await page.getByRole('treeitem', { name: 'Local MySQL' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'sales' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'orders' }).press('Enter');
  await expect(page.getByRole('grid', { name: 'Table data grid' })).toBeVisible();
  const insert = page.getByRole('button', { name: 'Insert row' });
  await expect(insert).toBeEnabled();
  await insert.click();
  await expect(page.getByText('Choose values or leave fields to database defaults.')).toBeVisible();
  await page.getByRole('dialog', { name: 'Insert row' }).getByRole('button', { name: 'Cancel' }).click();
  const grid = page.getByRole('grid', { name: 'Table data grid' });
  await grid.getByRole('gridcell', { name: 'Sài Gòn' }).dblclick();
  await page.getByRole('textbox', { name: 'Value', exact: true }).fill('Hà Nội');
  await page.getByRole('button', { name: 'Stage change' }).click();
  await page.getByRole('button', { name: 'Review 1 change' }).click();
  await page.getByRole('button', { name: 'Apply transaction' }).click();
  await expect(page.getByText('Saved 1 change')).toBeVisible();
  const edits = await page.evaluate(() => (window as unknown as { __rowquillFixture: { tableEdits: unknown[] } }).__rowquillFixture.tableEdits);
  expect(edits).toEqual([expect.objectContaining({ operations: [
    { kind: 'update', identity: { originalPk: ['9223372036854775807'], rowVersion: '12' }, values: { customer: 'Hà Nội' } },
  ] })]);
  await expect(grid.getByRole('gridcell', { name: 'Hà Nội' })).toBeVisible();
});

test('runs the first MySQL statement at the caret when only the session can place a backslash', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('rowquill.fixture.profiles', JSON.stringify([{
    id: '0b553091-a991-4c12-9a0a-5101cd730f88', label: 'Local MySQL', host: 'localhost', user: 'root', database: 'sales', port: 3306,
    engine: 'mysql', environment: 'local', tls: { mode: 'verifyFull' }, saveHistory: true,
  }])));
  await mountFixture(page);
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local MySQL / sales' });
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText("SELECT 'a\\'; b';");
  await editor.press('ControlOrMeta+Enter');
  const grid = page.getByRole('grid', { name: 'Query result grid' });
  await expect(grid.getByRole('gridcell', { name: 'Sài Gòn' })).toBeVisible();
  await editor.press('ControlOrMeta+Enter');
  const fixture = () => page.evaluate(() => {
    const { invocations, queryRequests } = (window as unknown as { __rowquillFixture: { invocations: string[]; queryRequests: { sql: string }[] } }).__rowquillFixture;
    return { opened: invocations.filter(call => call === 'open_session').length, sql: queryRequests.map(request => request.sql) };
  });
  await expect.poll(fixture).toEqual({ opened: 1, sql: ["SELECT 'a\\'; b';", "SELECT 'a\\'; b';"] });
});
