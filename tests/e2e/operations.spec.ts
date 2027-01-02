import { expect, test } from '@playwright/test';
import { mountFixture } from './mvpFixture';

test('S09 exports filtered audit metadata independently of query history', async ({ page }) => {
  await mountFixture(page, { safetyFixture: true });
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  await page.getByText('Settings', { exact: true }).click();
  await page.getByRole('button', { name: 'Connection safety' }).click();
  const safety = page.getByRole('dialog', { name: 'Connection safety' });
  await safety.getByRole('checkbox', { name: 'Record local audit events' }).check();
  await safety.getByRole('button', { name: 'Save safety settings' }).click();
  await expect(safety).toBeHidden();
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText("UPDATE orders SET customer = 'audit-sentinel-42' WHERE n = 8;");
  await page.getByRole('button', { name: /^Run / }).click();
  await expect(page.getByRole('button', { name: /^Run / })).toBeEnabled();
  await page.getByRole('button', { name: 'Open query history' }).click();
  const history = page.getByRole('dialog', { name: 'Query history' });
  await expect(history.getByText(/audit-sentinel-42/)).toBeVisible();
  await history.getByRole('button', { name: 'Clear history' }).click();
  await history.getByRole('button', { name: 'Clear', exact: true }).click();
  await expect(history.getByText('No matching runs.')).toBeVisible();
  await history.getByRole('button', { name: 'Close history' }).click();
  await page.getByText('Tools', { exact: true }).first().click();
  await page.getByRole('button', { name: 'Local audit log' }).click();
  const audit = page.getByRole('dialog', { name: 'Local audit log' });
  await audit.getByRole('combobox', { name: 'Audit outcome' }).selectOption('succeeded');
  await expect(audit.getByText('SQL statement', { exact: true }).last()).toBeVisible();
  await expect(audit.getByText(/audit-sentinel-42/)).toHaveCount(0);
  await audit.getByRole('button', { name: 'Export audit log' }).click();
  const entries = await page.evaluate(() => (window as unknown as { __rowquillFixture: { exportedAudits: unknown[][] } }).__rowquillFixture.exportedAudits);
  expect(entries.at(-1)).toEqual([expect.objectContaining({ operation: 'sql', outcome: 'succeeded', affectedRows: '1' })]);
  expect(JSON.stringify(entries)).not.toContain('audit-sentinel-42');
});

test('reviews Git layers by keyboard and reopens an existing SQL draft', async ({ page }) => {
  await mountFixture(page);
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  await expect(editor).toBeVisible();
  await page.keyboard.press('ControlOrMeta+Alt+g');
  const git = page.getByRole('dialog', { name: 'Git workspace' });
  await git.getByRole('button', { name: 'Choose repository folder' }).press('Enter');
  const file = git.getByRole('button', { name: /reports\/orders\.sql/ });
  await expect(file).toBeVisible();
  await file.press('ArrowDown');
  await expect(git.getByRole('button', { name: /scratch\.sql/ })).toBeFocused();
  await page.keyboard.press('ArrowUp');
  await git.getByRole('button', { name: 'Staged', exact: true }).press('Enter');
  await expect(git.getByLabel('SQL patch')).toContainText('+SELECT 20;');
  await git.getByRole('button', { name: 'Working tree', exact: true }).press('Enter');
  await expect(git.getByLabel('SQL patch')).toContainText('+SELECT 30;');
  await git.getByRole('button', { name: 'Open in editor' }).press('Enter');
  await expect(page.getByRole('tab', { name: /orders\.sql/ })).toBeVisible();
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText('SELECT 31;');
  await page.evaluate(() => (window as unknown as { __rowquillFixture: { stageGitFile(): void } }).__rowquillFixture.stageGitFile());
  await page.keyboard.press('ControlOrMeta+Alt+g');
  await expect(git.getByRole('button', { name: 'Working tree', exact: true })).toBeDisabled();
  await expect(git.getByLabel('SQL patch')).toContainText('+SELECT 20;');
  await git.getByRole('button', { name: 'Open in editor' }).press('Enter');
  await expect(page.getByRole('tab', { name: /orders\.sql/ })).toHaveCount(1);
  await expect(page.getByRole('region', { name: 'SQL editor' })).toContainText('SELECT 31;');
});

test('filters server lock waits and jumps to the blocker', async ({ page }) => {
  await mountFixture(page);
  await expect(page.getByRole('treeitem', { name: 'Local PostgreSQL' })).toBeVisible();
  await page.keyboard.press('ControlOrMeta+Alt+a');
  const panel = page.getByRole('dialog', { name: 'Sessions and locks' });
  await expect(panel.getByText('transactionid')).toBeVisible();
  await panel.getByRole('checkbox', { name: 'Lock waits only' }).check();
  await expect(panel.getByRole('button', { name: 'Inspect session 42' })).toHaveCount(0);
  await panel.getByRole('button', { name: 'Inspect session 62' }).press('Enter');
  await panel.getByRole('button', { name: 'Go to session 42' }).press('Enter');
  await expect(panel.getByRole('button', { name: 'Inspect session 42' })).toBeFocused();
  await expect(panel.getByRole('region', { name: 'Session details' })).toContainText('idle in transaction');
  await page.evaluate(() => (window as unknown as { __rowquillFixture: { failActivity(): void } }).__rowquillFixture.failActivity());
  await page.keyboard.press('F5');
  await expect(panel.getByRole('alert')).toContainText('The activity connection closed.');
  await expect(panel.getByRole('button', { name: 'Inspect session 42' })).toHaveCount(0);
  await expect(panel.getByRole('button', { name: 'Refresh activity' })).toBeEnabled();
});

test('opening a Git file refreshes a clean tab and keeps edits', async ({ page }) => {
  await mountFixture(page);
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  const region = page.getByRole('region', { name: 'SQL editor' });
  const git = page.getByRole('dialog', { name: 'Git workspace' });
  const setText = (text: string) => page.evaluate(value =>
    (window as unknown as { __rowquillFixture: { setGitFile(text: string): void } }).__rowquillFixture.setGitFile(value), text);
  const open = async () => {
    await page.keyboard.press('ControlOrMeta+Alt+g');
    await git.getByRole('button', { name: 'Open in editor' }).press('Enter');
  };
  // The first load on a cold dev server can take longer than an assertion waits.
  await editor.waitFor();
  await page.keyboard.press('ControlOrMeta+Alt+g');
  await git.getByRole('button', { name: 'Choose repository folder' }).press('Enter');
  await git.getByRole('button', { name: 'Open in editor' }).press('Enter');
  await expect(region).toContainText('SELECT 30;');
  await setText('SELECT 40;');
  await open();
  await expect(region).toContainText('SELECT 40;');
  await expect(page.getByRole('tab', { name: /orders\.sql/ }).locator('[aria-label="Unsaved changes"]')).toHaveCount(0);
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText('SELECT 41;');
  await setText('SELECT 50;');
  await open();
  await expect(region).toContainText('SELECT 41;');
  await expect(page.getByText('This file differs from the version on disk. Your unsaved edits were kept.')).toBeVisible();
});
