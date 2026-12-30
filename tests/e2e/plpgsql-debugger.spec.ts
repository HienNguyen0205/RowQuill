import { expect, test } from '@playwright/test';
import { mountFixture } from './mvpFixture';

const debugShortcut = process.platform === 'darwin' ? 'Meta+Shift+d' : 'Control+Alt+d';

test('opens a PL/pgSQL procedure from the tree and controls the debugger by keyboard', async ({ page }) => {
  await mountFixture(page, { debuggerFixture: true });
  await page.getByRole('treeitem', { name: 'Local PostgreSQL' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'public' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'apply_value' }).press(debugShortcut);
  const panel = page.getByRole('dialog', { name: 'PL/pgSQL debugger' });
  await expect(panel.getByText(/CALL "public"."apply_value"/)).toBeVisible();
  await panel.getByRole('button', { name: 'Set breakpoint at line 5' }).press('F9');
  await expect(panel.getByRole('button', { name: 'Remove breakpoint at line 5' })).toBeVisible();
  await panel.getByLabel('n · integer').fill('7');
  await page.keyboard.press('F5');
  await expect(panel.getByText('Paused at line 5')).toBeVisible();
  await expect(panel.getByRole('rowheader', { name: 'total', exact: true })).toBeVisible();
  await expect(panel.getByRole('cell', { name: '8', exact: true })).toBeVisible();
  await panel.getByRole('button', { name: 'Remove breakpoint at line 5' }).press('F9');
  await expect(panel.getByRole('button', { name: 'Set breakpoint at line 5' })).toBeFocused();
  await page.keyboard.press('F10');
  await expect(panel.getByText('Paused at line 6')).toBeVisible();
  await page.keyboard.press('Shift+F5');
  await expect(panel.getByText('Debugging stopped.')).toBeVisible();
  await expect(panel.getByRole('rowheader', { name: 'total', exact: true })).toHaveCount(0);
  await page.keyboard.press('Escape');
  await expect(panel).toHaveCount(0);
  await expect(page.getByRole('textbox', { name: 'SQL editor input' })).toBeFocused();
});

test('clears paused values when closing the desktop window reports an error', async ({ page }) => {
  await mountFixture(page, { debuggerFixture: true });
  await page.getByRole('treeitem', { name: 'Local PostgreSQL' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'public' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'apply_value' }).press(debugShortcut);
  const panel = page.getByRole('dialog', { name: 'PL/pgSQL debugger' });
  await panel.getByRole('button', { name: 'Start debugging' }).press('F5');
  await expect(panel.getByRole('rowheader', { name: 'total', exact: true })).toBeVisible();
  await page.evaluate(() => {
    const fixture = (window as unknown as { __rowquillFixture: { failDebuggerClose(): void; close(): void } }).__rowquillFixture;
    fixture.failDebuggerClose();
    fixture.close();
  });
  await expect(panel).toHaveCount(0);
  await expect(page.getByRole('alert').filter({ hasText: 'Debugger transaction closure could not be confirmed.' })).toBeVisible();
});

test('shows the server message and SQLSTATE when the routine fails', async ({ page }) => {
  await mountFixture(page, { debuggerFixture: true, debuggerFailure: true });
  await page.getByRole('treeitem', { name: 'Local PostgreSQL' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'public' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'apply_value' }).press(debugShortcut);
  const panel = page.getByRole('dialog', { name: 'PL/pgSQL debugger' });
  await expect(panel.getByRole('button', { name: 'Start debugging' })).toBeEnabled();
  await page.keyboard.press('F5');
  await expect(panel.getByText('Paused at line 5')).toBeVisible();
  await page.keyboard.press('F5');
  await expect(panel.getByRole('alert')).toContainText('order 8 is locked · SQLSTATE 55000');
  await expect(panel.getByRole('button', { name: 'Start debugging' })).toBeEnabled();
});
