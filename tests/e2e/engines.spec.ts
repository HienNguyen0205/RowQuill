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
  await expect(page.getByRole('button', { name: 'Explain', exact: true })).toHaveCount(0);
  await expect(page.getByRole('button', { name: /Rename SQL symbol/ })).toHaveCount(0);
  await page.getByText('SQL tools', { exact: true }).click();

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
  await page.getByRole('tab', { name: /Console 1/ }).click();
  await expect(page.getByRole('contentinfo')).toContainText('MySQL');
  await expect(editor).toHaveValue(/mysql_result/);
  await expect(results.getByRole('gridcell', { name: '9223372036854775807', exact: true })).toBeVisible();

  await page.getByRole('treeitem', { name: 'Local MySQL' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'sales' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'orders' }).press('Enter');
  await expect(page.getByRole('grid', { name: 'Table data grid' })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Insert row' })).toBeDisabled();
});
