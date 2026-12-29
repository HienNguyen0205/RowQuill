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
