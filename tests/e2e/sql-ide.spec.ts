import { expect, test } from '@playwright/test';
import { mountFixture } from './mvpFixture';

test('inspects a statement and previews a quick fix and selective alias rename with the keyboard', async ({ page }) => {
  await mountFixture(page);
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText('SELECT o.quantty, o.id FROM orders AS o;');
  await editor.press('Alt+Enter');
  const inspect = page.getByRole('dialog', { name: 'Inspect SQL' });
  await expect(inspect.getByText('o has no column named quantty.')).toBeVisible();
  await inspect.getByRole('button', { name: 'Use quantity' }).press('Enter');
  await expect(inspect.getByRole('checkbox', { name: /quantty/ })).toBeChecked();
  await inspect.getByRole('button', { name: 'Apply selected edits' }).press('Enter');
  await expect(inspect).toBeHidden();
  await expect(editor).toBeFocused();
  await expect(page.getByRole('region', { name: 'SQL editor' })).toContainText('o.quantity');
  await editor.press('Shift+F6');
  await expect(page.getByRole('treeitem', { name: 'Local PostgreSQL' })).toBeFocused();
  await editor.focus();
  await editor.press('ArrowLeft');
  await editor.press('ControlOrMeta+Alt+r');
  const rename = page.getByRole('dialog', { name: 'Rename SQL symbol' });
  await rename.getByRole('textbox', { name: 'New name' }).fill('item');
  await rename.getByRole('button', { name: 'Preview rename' }).press('Enter');
  await expect(rename.getByRole('checkbox')).toHaveCount(3);
  await rename.getByRole('checkbox').nth(1).press('Space');
  await expect(rename.getByText('Some occurrences will keep the original name.')).toBeVisible();
  await rename.getByRole('button', { name: 'Apply selected edits' }).press('Enter');
  await expect(page.getByRole('region', { name: 'SQL editor' })).toContainText('SELECT item.quantity, o.id FROM orders AS item;');
  await editor.press('ControlOrMeta+z');
  await expect(page.getByRole('region', { name: 'SQL editor' })).toContainText('SELECT o.quantity, o.id FROM orders AS o;');
});

test('completes and highlights a keyword and opens find in the editor', async ({ page }) => {
  await mountFixture(page);
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  await editor.press('ControlOrMeta+a');
  await page.keyboard.type('SEL');
  await expect(page.locator('.suggest-widget.visible')).toContainText('SELECT');
  await page.keyboard.press('Enter');
  const keyword = page.locator('.view-line span span').first();
  await expect(keyword).toHaveText('SELECT');
  await expect(keyword).toHaveCSS('color', 'rgb(127, 207, 234)');
  await page.keyboard.press('ControlOrMeta+f');
  await expect(page.locator('.find-widget.visible')).toBeVisible();
});
