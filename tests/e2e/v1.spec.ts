import { expect, test } from '@playwright/test';
import { mountFixture } from './mvpFixture';

test('saves the explained SQL even after editing the console and compares it later', async ({ page }) => {
  await mountFixture(page, { crossSource: true });
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local SQLite / main' });
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  const panel = page.getByRole('region', { name: 'Execution plan' });
  async function edit(sql: string) {
    await page.getByRole('region', { name: 'SQL editor' }).click();
    await editor.press('ControlOrMeta+a');
    await page.keyboard.insertText(sql);
    await expect(editor).toHaveValue(sql);
  }
  async function explain() {
    await page.getByText('SQL tools', { exact: true }).click();
    await page.getByRole('button', { name: 'Explain', exact: true }).click();
    await expect(panel).toBeVisible();
  }
  await edit('SELECT 10');
  await explain();
  await edit('SELECT 20');
  await panel.getByRole('button', { name: 'Save plan' }).click();
  await expect(panel.getByRole('option', { name: /SELECT 10/ })).toHaveCount(1);
  await explain();
  await panel.getByLabel('Compare with').selectOption({ index: 1 });
  await expect(panel.getByText('SELECT 20', { exact: true })).toBeVisible();
  await expect(panel.getByRole('table')).toHaveCount(0);
  await panel.getByRole('button', { name: 'Delete', exact: true }).click();
  await expect(panel.getByRole('option', { name: /SELECT 10/ })).toHaveCount(0);
});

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
