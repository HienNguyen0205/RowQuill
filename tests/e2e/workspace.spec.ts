import { expect, test, type Page } from '@playwright/test';
import { mountFixture } from './mvpFixture';

test('restores draft, pane size and theme after a reload', async ({ page }) => {
  await mountFixture(page);
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText('SELECT 42 -- restored draft');
  await page.getByRole('button', { name: 'Toggle light / dark theme' }).click();
  const splitter = page.getByRole('separator', { name: 'Connections width' });
  await splitter.press('ArrowRight');
  await expect(splitter).toHaveAttribute('aria-valuenow', '272');
  await expect.poll(() => page.evaluate(() => localStorage.getItem('rowquill.fixture.workspace'))).toContain('SELECT 42 -- restored draft');
  await page.reload();
  await expect(page.getByRole('tab', { name: /Console 1/ })).toBeVisible();
  await expect(page.getByRole('region', { name: 'SQL editor' })).toContainText('restored draft');
  await expect(splitter).toHaveAttribute('aria-valuenow', '272');
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'light');
  await expect(page.getByText(/No active session/)).toBeVisible();
});

async function openTransaction(page: Page) {
  await mountFixture(page, { entraTransaction: true });
  await page.getByRole('treeitem', { name: 'Local PostgreSQL' }).press('Enter');
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText('BEGIN;');
  await page.keyboard.press('ControlOrMeta+Enter');
  await expect(page.getByText('In transaction', { exact: true }).first()).toBeVisible();
}

const invocations = (page: Page) => page.evaluate(() => (window as unknown as { __rowquillFixture: { invocations: string[] } }).__rowquillFixture.invocations);
const closeWindow = (page: Page) => page.evaluate(() => (window as unknown as { __rowquillFixture: { close(): unknown } }).__rowquillFixture.close());

function answerPrompts(page: Page, accept: boolean) {
  const messages: string[] = [];
  page.on('dialog', prompt => { messages.push(prompt.message()); void (accept ? prompt.accept() : prompt.dismiss()); });
  return messages;
}

test('keeps an open transaction when closing its tab is declined', async ({ page }) => {
  await openTransaction(page);
  const messages = answerPrompts(page, false);
  await page.getByRole('button', { name: 'Close Console 1' }).click();
  expect(messages).toEqual(['This console has a running query or an open transaction. Close it and lose uncommitted work?']);
  expect(await invocations(page)).not.toContain('close_session');
  await expect(page.getByText('In transaction', { exact: true }).first()).toBeVisible();
});

test('keeps the window open when discarding a transaction is declined', async ({ page }) => {
  await openTransaction(page);
  const messages = answerPrompts(page, false);
  await closeWindow(page);
  expect(messages).toEqual(['Some consoles have a running query or an open transaction. Close Rowquill and lose uncommitted work?']);
  expect(await invocations(page)).not.toContain('plugin:window|destroy');
});

test('closes the window after the transaction prompt is accepted', async ({ page }) => {
  await openTransaction(page);
  const messages = answerPrompts(page, true);
  await closeWindow(page);
  await expect.poll(() => invocations(page)).toContain('plugin:window|destroy');
  expect(messages).toHaveLength(1);
});

const removeQuestion = 'Remove this connection and its saved credentials? Query history is kept.';

async function chooseRemove(page: Page) {
  await page.getByRole('treeitem', { name: 'Local PostgreSQL' }).press('Shift+F10');
  await page.getByRole('button', { name: 'Remove connection…' }).press('Enter');
}

test('removes a connection from the explorer and keeps its SQL', async ({ page }) => {
  await mountFixture(page);
  const connection = page.getByRole('treeitem', { name: 'Local PostgreSQL' });
  const select = page.getByRole('combobox', { name: 'Console connection' });
  await select.selectOption({ label: 'Local PostgreSQL / postgres' });
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText('SELECT 7 -- keep me');
  let accept = false;
  const messages: string[] = [];
  page.on('dialog', prompt => { messages.push(prompt.message()); void (accept ? prompt.accept() : prompt.dismiss()); });
  await chooseRemove(page);
  await expect(connection).toBeFocused();
  expect(await invocations(page)).not.toContain('remove_connection');
  accept = true;
  await chooseRemove(page);
  await expect(connection).toHaveCount(0);
  await expect(select).toHaveValue('');
  await expect(page.getByRole('region', { name: 'SQL editor' })).toContainText('keep me');
  expect(messages).toEqual([removeQuestion, removeQuestion]);
});

test('keeps a connection with an open transaction and says why', async ({ page }) => {
  await openTransaction(page);
  const messages = answerPrompts(page, true);
  const reason = 'Commit or roll back open transactions before changing this connection.';
  await chooseRemove(page);
  await expect(page.locator('.workspace-notice')).toContainText(reason);
  await expect(page.getByRole('treeitem', { name: 'Local PostgreSQL' })).toBeFocused();
  await page.getByRole('button', { name: 'Dismiss notice' }).click();
  await page.getByRole('treeitem', { name: 'Local PostgreSQL' }).press('Shift+F10');
  await page.getByRole('button', { name: 'Edit connection' }).press('Enter');
  const edit = page.getByRole('dialog', { name: 'Edit connection' });
  await edit.getByRole('button', { name: 'Remove connection…' }).press('Enter');
  await expect(edit.getByRole('alert')).toContainText(reason);
  await expect(edit.getByRole('button', { name: 'Remove connection…' })).toBeFocused();
  expect(messages).toEqual([removeQuestion, removeQuestion]);
  expect(await invocations(page)).not.toContain('remove_connection');
  await expect(page.getByText('In transaction', { exact: true }).first()).toBeVisible();
});

test('takes no input while a connection is being removed', async ({ page }) => {
  await mountFixture(page, { holdRemoval: true });
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  const run = (await page.getByRole('button', { name: /^Run/ }).boundingBox())!;
  answerPrompts(page, true);
  await chooseRemove(page);
  await expect.poll(() => invocations(page)).toContain('remove_connection');
  await page.keyboard.press('Escape');
  await page.keyboard.press('Escape');
  await page.mouse.click(run.x + run.width / 2, run.y + run.height / 2);
  await page.keyboard.press('ControlOrMeta+Enter');
  await page.keyboard.press('ControlOrMeta+t');
  expect(await invocations(page)).not.toContain('open_session');
  await expect(page.getByRole('tab')).toHaveCount(1);
  await expect(page.getByRole('dialog', { name: 'Removing connection' })).toBeVisible();
  await closeWindow(page);
  await expect.poll(() => invocations(page)).toContain('plugin:window|destroy');
  await page.evaluate(() => (window as unknown as { __rowquillFixture: { releaseRemoval(): void } }).__rowquillFixture.releaseRemoval());
  await expect(page.getByRole('dialog')).toHaveCount(0);
  await expect(page.getByRole('treeitem', { name: 'Local PostgreSQL' })).toHaveCount(0);
});
