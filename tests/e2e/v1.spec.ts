import { expect, test } from '@playwright/test';
import { mountFixture } from './mvpFixture';

test('opens v1 help from the keyboard and returns focus to the SQL editor', async ({ page }) => {
  await mountFixture(page);
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  await editor.press('F1');
  const help = page.getByRole('dialog', { name: 'RowQuill help' });
  await expect(help.getByText(/PostgreSQL 16–18/)).toBeVisible();
  await expect(help.getByText(process.platform === 'darwin' ? 'Cmd+Shift+Enter' : 'Ctrl+Shift+Enter')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(help).toBeHidden();
  await expect(editor).toBeFocused();
});

test('retains the first statement result when the next statement fails', async ({ page }) => {
  await mountFixture(page, { failScript: true });
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText('SELECT 42 AS first; SELECT 1 / 0; SELECT 99 AS skipped;');
  await editor.press('ControlOrMeta+Shift+Enter');
  await expect(page.getByRole('region', { name: 'Query results' }).getByRole('alert')).toContainText('division by zero');
  const grid = page.getByRole('grid', { name: 'Query result grid' });
  await expect(grid.getByRole('gridcell', { name: '42', exact: true })).toBeVisible();
  await expect(grid.getByRole('gridcell', { name: '99', exact: true })).toHaveCount(0);
});
