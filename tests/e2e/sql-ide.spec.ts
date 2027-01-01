import { expect, test, type Page } from '@playwright/test';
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

async function consoleEditor(page: Page, text: string) {
  await mountFixture(page);
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText(text);
  return editor;
}

const call = (page: Page, name: string) => page.evaluate(name =>
  (window as unknown as { __rowquillFixture: Record<string, () => void> }).__rowquillFixture[name](), name);
const ran = (page: Page) => page.evaluate(() => (window as unknown as {
  __rowquillFixture: { invocations: string[] };
}).__rowquillFixture.invocations.filter(name => name === 'open_session' || name === 'start_query'));

test('E02 lists findings at their UTF-16 position, filters them and steps through overlapping ones', async ({ page }) => {
  await consoleEditor(page, "SELECT '🪶🪶'; DELETE FROM quantty;\n-- DELETE FROM customers;\nSELEC 1;");
  await page.getByRole('button', { name: /^Problems/ }).click();
  const problems = page.getByRole('region', { name: 'Problems' });
  const findings = problems.getByRole('listitem');
  await expect(findings).toHaveCount(3);
  await expect(findings.nth(0)).toContainText('delete_without_where · 2');
  await problems.getByRole('combobox', { name: 'Severity' }).selectOption('error');
  await expect(findings).toHaveCount(1);
  await expect(findings).toContainText('parser · 3');
  await problems.getByRole('combobox', { name: 'Severity' }).selectOption('');
  await problems.getByRole('combobox', { name: 'Statement' }).selectOption('2');
  await expect(findings).toHaveCount(2);
  const next = problems.getByRole('button', { name: 'Next problem' });
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  await editor.press('ControlOrMeta+Home');
  await next.click();
  await next.click();
  // The column sits inside the DELETE that was selected first.
  await page.keyboard.insertText('orders');
  await expect(page.getByRole('region', { name: 'SQL editor' })).toContainText("SELECT '🪶🪶'; DELETE FROM orders;");
  expect(await ran(page)).toEqual([]);
});

test('E02 keeps only the findings of the latest text', async ({ page }) => {
  const editor = await consoleEditor(page, 'SELECT 1;');
  await page.getByRole('button', { name: /^Problems/ }).click();
  const problems = page.getByRole('region', { name: 'Problems' });
  await expect(problems).toContainText('No matching SQL problems.');
  const inspections = () => page.evaluate(() => (window as unknown as { __rowquillFixture: { invocations: string[] } })
    .__rowquillFixture.invocations.filter(name => name === 'inspect_sql').length);
  const before = await inspections();
  await call(page, 'holdInspect');
  await editor.press('ControlOrMeta+End');
  await page.keyboard.insertText(' DELETE FROM orders;');
  await expect.poll(inspections).toBe(before + 1);
  await page.keyboard.insertText(' SELEC 1;');
  await expect.poll(inspections).toBe(before + 2);
  await call(page, 'releaseInspect');
  await expect(problems.getByRole('listitem')).toHaveCount(2);
  await expect(page.locator('.monaco-editor .squiggly-error')).toHaveCount(1);
  await expect(page.locator('.monaco-editor .squiggly-warning')).toHaveCount(1);
});

test('E02 explains missing permissions and stays off after a reload without adding providers', async ({ page }) => {
  await consoleEditor(page, 'DELETE FROM orders;');
  await page.getByRole('button', { name: /^Problems/ }).click();
  const problems = page.getByRole('region', { name: 'Problems' });
  const live = problems.getByRole('checkbox', { name: 'Live SQL lint' });
  const warnings = page.locator('.monaco-editor .squiggly-warning');
  await expect(warnings).toHaveCount(1);
  for (let round = 0; round < 2; round++) {
    await live.uncheck();
    await expect(warnings).toHaveCount(0);
    await live.check();
    await expect(warnings).toHaveCount(1);
  }
  await call(page, 'revokeMetadata');
  await live.uncheck();
  await live.check();
  await expect(problems).toContainText('Some checks are unavailable for this dialect, SQL scope, or database permissions.');
  await live.uncheck();
  await page.reload();
  await page.getByRole('button', { name: /^Problems/ }).click();
  await expect(live).not.toBeChecked();
});

test('E02 leaves a file over 256 KiB to the manual check', async ({ page }) => {
  const editor = await consoleEditor(page, 'DELETE FROM orders;');
  await expect(page.locator('.monaco-editor .squiggly-warning')).toHaveCount(1);
  await editor.evaluate(element => {
    const clipboardData = new DataTransfer();
    clipboardData.setData('text/plain', `\n${`-- ${'x'.repeat(1020)}\n`.repeat(257)}`);
    element.dispatchEvent(new ClipboardEvent('paste', { clipboardData, bubbles: true, cancelable: true }));
  });
  await page.getByRole('button', { name: /^Problems/ }).click();
  await expect(page.getByRole('region', { name: 'Problems' })).toContainText('Use Inspect SQL to check the current statement in large files.');
  await expect(page.locator('.monaco-editor .squiggly-warning')).toHaveCount(0);
});

async function previewLimit(page: Page) {
  const editor = await consoleEditor(page, "SELECT '🪶' LIMIT 5,10;");
  await editor.press('ControlOrMeta+.');
  await page.getByText('Convert LIMIT syntax', { exact: true }).click();
  return { editor, preview: page.getByRole('region', { name: 'SQL action preview' }), sql: page.getByRole('region', { name: 'SQL editor' }) };
}

test('E03 previews a quick fix, applies it and reverses it with one undo', async ({ page }) => {
  const { editor, preview, sql } = await previewLimit(page);
  await expect(preview).toContainText('10 OFFSET 5');
  await expect(sql).toContainText('LIMIT 5,10;');
  const apply = preview.getByRole('button', { name: 'Apply SQL fix' });
  await expect(apply).toBeFocused();
  await apply.press('Enter');
  await expect(preview).toBeHidden();
  await expect(editor).toBeFocused();
  await expect(sql).toContainText("SELECT '🪶' LIMIT 10 OFFSET 5;");
  await editor.press('ControlOrMeta+z');
  await expect(sql).toContainText("SELECT '🪶' LIMIT 5,10;");
  expect(await ran(page)).toEqual([]);
});

test('E03 opens from the toolbar and after an analysis slower than the editor waits', async ({ page }) => {
  const editor = await consoleEditor(page, "SELECT '🪶' LIMIT 5,10;");
  const action = page.getByText('Convert LIMIT syntax', { exact: true });
  await page.getByRole('button', { name: 'Quick Fix' }).click();
  await expect(action).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(action).toHaveCount(0);
  await call(page, 'holdInspect');
  await editor.press('ArrowLeft');
  await editor.press('ControlOrMeta+.');
  await page.waitForTimeout(1200); // Monaco replaces a pending request 750 ms after the caret moved.
  await call(page, 'releaseInspect');
  await expect(action).toBeVisible();
});

test('E03 blocks a preview whose SQL or catalog changed and creates a new one', async ({ page }) => {
  const { editor, preview, sql } = await previewLimit(page);
  const apply = preview.getByRole('button', { name: 'Apply SQL fix' });
  const refresh = preview.getByRole('button', { name: 'Refresh preview' });
  await editor.press('ControlOrMeta+Home');
  await page.keyboard.insertText('SELECT 1; ');
  await expect(apply).toBeDisabled();
  await expect(preview.getByRole('alert')).toContainText('SQL or metadata changed.');
  await editor.press('ControlOrMeta+End');
  await refresh.click();
  await expect(apply).toBeEnabled();
  await call(page, 'refreshCatalog');
  await apply.click();
  await expect(preview.getByRole('alert')).toContainText('SQL or metadata changed.');
  await expect(sql).toContainText('LIMIT 5,10;');
  await refresh.click();
  await expect(apply).toBeEnabled();
  await apply.click();
  await expect(sql).toContainText("SELECT 1; SELECT '🪶' LIMIT 10 OFFSET 5;");
  await editor.press('ControlOrMeta+.');
  await page.getByText('Convert LIMIT syntax', { exact: true }).waitFor({ state: 'detached' });
});

test('E04 virtualizes 500 statements, filters them and jumps with the keyboard', async ({ page }) => {
  const lines = Array.from({ length: 499 }, (_, index) => `SELECT '🪶', ${index + 1};`);
  lines.splice(300, 0, 'WITH totals AS (SELECT 1) SELECT * FROM totals;');
  await consoleEditor(page, lines.join('\n'));
  await page.getByRole('button', { name: 'Outline' }).click();
  const outline = page.getByRole('region', { name: 'Outline' });
  const entries = outline.getByRole('option');
  await expect(outline).toContainText('501 outline entries');
  expect(await entries.count()).toBeLessThan(60);
  await expect(entries.first()).toHaveAttribute('aria-setsize', '501');
  await outline.getByRole('searchbox', { name: 'Filter outline' }).fill('totals');
  await expect(entries).toHaveCount(2);
  const list = outline.getByRole('listbox', { name: 'Outline entries' });
  await list.press('Home');
  await list.press('ArrowDown');
  await expect(entries.nth(1)).toHaveAttribute('aria-selected', 'true');
  await expect(entries.nth(1)).toContainText('CTE');
  await expect(entries.nth(1)).toContainText('Line 301');
  await list.press('Enter');
  await expect(page.getByRole('textbox', { name: 'SQL editor input' })).toBeFocused();
  await page.keyboard.insertText('grand_');
  await expect(page.getByRole('region', { name: 'SQL editor' })).toContainText('WITH grand_totals AS');
  expect(await ran(page)).toEqual([]);
});

test('E04 follows the cursor and keeps lines right in a CRLF file', async ({ page }) => {
  await mountFixture(page);
  await page.getByRole('button', { name: 'Open SQL file' }).click();
  await expect(page.getByRole('tab', { name: /report\.sql/ })).toBeVisible();
  await page.getByRole('button', { name: 'Outline' }).click();
  const entries = page.getByRole('region', { name: 'Outline' }).getByRole('option');
  await expect(entries).toHaveCount(2);
  await entries.nth(1).click();
  await page.keyboard.insertText('/* here */ ');
  await expect(entries.nth(1)).toContainText('/* here */ SELECT 2;');
  await expect(entries.nth(1)).toHaveAttribute('aria-selected', 'true');
  await page.getByRole('textbox', { name: 'SQL editor input' }).press('ControlOrMeta+Home');
  await expect(entries.nth(0)).toHaveAttribute('aria-selected', 'true');
});
