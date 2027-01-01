import { expect, test, type Page } from '@playwright/test';
import { mountFixture } from './mvpFixture';

test('restores draft, pane size and theme after a reload', async ({ page }) => {
  await mountFixture(page);
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText('SELECT 42 -- restored draft');
  await page.locator('summary[aria-label="Settings"]').click();
  await page.getByRole('button', { name: 'Toggle light / dark theme' }).click();
  const splitter = page.getByRole('separator', { name: 'Connections width' });
  await splitter.press('ArrowRight');
  await expect(splitter).toHaveAttribute('aria-valuenow', '272');
  await expect.poll(() => page.evaluate(() => localStorage.getItem('rowquill.fixture.workspace'))).toContain('"explorerWidth":272');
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

const closeQuestion = 'Some consoles have a running query or an open transaction. Close RowQuill and lose uncommitted work?';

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
  expect(messages).toEqual([closeQuestion]);
  expect(await invocations(page)).not.toContain('plugin:window|destroy');
});

test('closes the window after the transaction prompt is accepted', async ({ page }) => {
  await openTransaction(page);
  const messages = answerPrompts(page, true);
  await closeWindow(page);
  await expect.poll(() => invocations(page)).toContain('plugin:window|destroy');
  expect(messages).toHaveLength(1);
});

async function startQuery(page: Page, options: Parameters<typeof mountFixture>[1]) {
  await mountFixture(page, options);
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  await page.getByRole('button', { name: /^Run/ }).click();
  await expect.poll(() => invocations(page)).toContain('start_query');
}

test('asks before closing the window during a running explain', async ({ page }) => {
  await mountFixture(page);
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  await page.getByText('SQL tools', { exact: true }).click();
  await page.getByRole('button', { name: 'Explain', exact: true }).click();
  await expect.poll(() => invocations(page)).toContain('explain_query');
  let accept = false;
  const messages: string[] = [];
  page.on('dialog', prompt => { messages.push(prompt.message()); void (accept ? prompt.accept() : prompt.dismiss()); });
  await closeWindow(page);
  expect(messages).toEqual([closeQuestion]);
  expect(await invocations(page)).not.toContain('plugin:window|destroy');
  accept = true;
  await closeWindow(page);
  expect(messages).toEqual([closeQuestion, closeQuestion]);
  expect(await invocations(page)).toContain('plugin:window|destroy');
});

async function startExplain(page: Page) {
  await mountFixture(page);
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  await page.getByText('SQL tools', { exact: true }).click();
  await page.getByRole('button', { name: 'Explain analyze…' }).click();
  await page.getByRole('button', { name: 'Execute with ANALYZE' }).click();
  await expect.poll(() => invocations(page)).toContain('explain_query');
}

test('cancels a running explain analyze and frees the console', async ({ page }) => {
  await startExplain(page);
  const cancel = page.getByRole('button', { name: 'Cancel query' });
  await expect(cancel).toBeEnabled();
  await cancel.click();
  await expect(page.locator('.workspace-notice')).toContainText('The execution plan was cancelled.');
  await expect(cancel).toBeDisabled();
  await expect(page.getByRole('button', { name: /^Run (Ctrl|Cmd)\+Enter$/ })).toBeEnabled();
  expect(await invocations(page)).toContain('cancel_explain');
});

test('closing the tab asks first and then stops its explain analyze', async ({ page }) => {
  await startExplain(page);
  let accept = false;
  const messages: string[] = [];
  page.on('dialog', prompt => { messages.push(prompt.message()); void (accept ? prompt.accept() : prompt.dismiss()); });
  const close = page.getByRole('button', { name: 'Close Console 1' });
  await close.click();
  expect(messages).toEqual(['This console has a running query or an open transaction. Close it and lose uncommitted work?']);
  expect(await invocations(page)).not.toContain('close_session');
  accept = true;
  await close.click();
  await expect.poll(() => invocations(page)).toContain('close_session');
  await expect(page.locator('.workspace-notice')).toHaveCount(0);
});

test('stops a running explain before the window closes', async ({ page }) => {
  await startExplain(page);
  answerPrompts(page, true);
  await closeWindow(page);
  const calls = await invocations(page);
  expect(calls.filter(call => ['cancel_explain', 'explain cancelled', 'plugin:window|destroy'].includes(call)))
    .toEqual(['cancel_explain', 'explain cancelled', 'plugin:window|destroy']);
});

const releaseSession = (page: Page, error?: object) => page.evaluate(problem =>
  (window as unknown as { __rowquillFixture: { releaseSession(error?: object): void } }).__rowquillFixture.releaseSession(problem), error);

async function startExplainWhileConnecting(page: Page) {
  await mountFixture(page, { holdSession: true });
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  await page.getByText('SQL tools', { exact: true }).click();
  await page.getByRole('button', { name: 'Explain', exact: true }).click();
  await expect.poll(() => invocations(page)).toContain('open_session');
}

test('cancels an explain that is still connecting and closes the late session', async ({ page }) => {
  await startExplainWhileConnecting(page);
  const cancel = page.getByRole('button', { name: 'Cancel query' });
  await cancel.click();
  await expect(cancel).toBeDisabled();
  await expect(page.getByRole('button', { name: /^Run (Ctrl|Cmd)\+Enter$/ })).toBeEnabled();
  await releaseSession(page);
  await expect.poll(() => invocations(page)).toContain('close_session');
  expect(await invocations(page)).not.toContain('explain_query');
  await expect(page.getByText(/No active session/)).toBeVisible();
});

test('a connection error after the cancel stays quiet', async ({ page }) => {
  await startExplainWhileConnecting(page);
  await page.getByRole('button', { name: 'Cancel query' }).click();
  await releaseSession(page, { code: 'connection', message: 'The server did not answer.', retryable: true });
  await page.evaluate(() => new Promise(resolve => setTimeout(resolve, 50)));
  await expect(page.locator('.workspace-notice')).toHaveCount(0);
});

test('closes a tab while its transaction is still connecting', async ({ page }) => {
  await mountFixture(page, { holdSession: true });
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  await page.locator('summary').filter({ hasText: 'Disconnected' }).click();
  await page.getByRole('button', { name: 'Begin transaction' }).click();
  await expect.poll(() => invocations(page)).toContain('open_session');
  await page.getByRole('button', { name: 'Close Console 1' }).click();
  await expect(page.getByRole('tab', { name: /Console 1/ })).toHaveCount(0);
  await releaseSession(page);
  await expect.poll(() => invocations(page)).toContain('close_session');
  expect(await invocations(page)).not.toContain('transaction_action');
});

test('stops a running query before the window closes', async ({ page }) => {
  await startQuery(page, { holdQuery: true });
  const messages = answerPrompts(page, true);
  await closeWindow(page);
  expect(messages).toEqual([closeQuestion]);
  const calls = await invocations(page);
  expect(calls.slice(-3)).toEqual(['cancel_query', 'query cancelled', 'plugin:window|destroy']);
  expect(calls.lastIndexOf('save_workspace')).toBeGreaterThanOrEqual(0);
  expect(calls.lastIndexOf('save_workspace')).toBeLessThan(calls.indexOf('cancel_query'));
});

test('closes the window when a running query does not stop', async ({ page }) => {
  await startQuery(page, { holdQuery: true, ignoreCancel: true });
  answerPrompts(page, true);
  await closeWindow(page);
  expect((await invocations(page)).slice(-2)).toEqual(['cancel_query', 'plugin:window|destroy']);
});

test('keeps a query running when the workspace cannot be saved before closing', async ({ page }) => {
  await startQuery(page, { holdQuery: true });
  answerPrompts(page, true);
  await page.evaluate(() => (window as unknown as { __rowquillFixture: { failSaves(): void } }).__rowquillFixture.failSaves());
  await closeWindow(page);
  await expect(page.locator('.workspace-notice')).toContainText('The workspace could not be saved.');
  expect(await invocations(page)).not.toContain('cancel_query');
  expect(await invocations(page)).not.toContain('plugin:window|destroy');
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

test('keeps the end of a query on another connection while a connection is removed', async ({ page }) => {
  await mountFixture(page, { crossSource: true, holdRemoval: true, holdQuery: true });
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local SQLite / main' });
  await page.getByRole('button', { name: /^Run/ }).click();
  await expect.poll(() => invocations(page)).toContain('start_query');
  answerPrompts(page, true);
  await chooseRemove(page);
  await expect.poll(() => invocations(page)).toContain('remove_connection');
  // Both in one task, so the end of the query is still queued when the removal goes on.
  await page.evaluate(() => {
    const fixture = (window as unknown as { __rowquillFixture: { releaseRemoval(): void; finishQuery(status: string): void } }).__rowquillFixture;
    fixture.finishQuery('succeeded');
    fixture.releaseRemoval();
  });
  await expect(page.getByRole('treeitem', { name: 'Local PostgreSQL' })).toHaveCount(0);
  await expect(page.getByRole('button', { name: /^Run/ })).toBeEnabled();
});

test('opens one new console when the removed connection had the only tab', async ({ page }) => {
  await mountFixture(page);
  await page.getByRole('treeitem', { name: 'Local PostgreSQL' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'public' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'orders' }).press('Enter');
  await expect(page.getByRole('tab')).toHaveText(['Console 1', 'orders']);
  await page.getByRole('button', { name: 'Close Console 1' }).click();
  answerPrompts(page, true);
  await chooseRemove(page);
  await expect(page.getByRole('tab')).toHaveText(['Console 2']);
  await expect(page.getByRole('tab', { selected: true })).toHaveCount(1);
  await expect(page.getByRole('textbox', { name: 'SQL editor input' })).toBeVisible();
});

test('keeps the end of a query while another tab is closed', async ({ page }) => {
  await startQuery(page, { holdQuery: true });
  await page.getByRole('button', { name: 'New console' }).click();
  await expect(page.getByRole('tab')).toHaveCount(2);
  await page.evaluate(() => {
    (window as unknown as { __rowquillFixture: { finishQuery(status: string): void } }).__rowquillFixture.finishQuery('succeeded');
    document.querySelector<HTMLElement>('[aria-label="Close Console 2"]')!.click();
  });
  await expect(page.getByRole('tab', { name: 'Console 1', selected: true })).toBeVisible();
  await expect(page.getByRole('button', { name: /^Run/ })).toBeEnabled();
  answerPrompts(page, true);
  await page.getByRole('button', { name: 'Close Console 1' }).click();
  await expect(page.getByRole('tab')).toHaveText(['Console 3']);
  await expect(page.getByRole('tab', { selected: true })).toHaveCount(1);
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

test('the page context menu opens only in text fields or on a selection', async ({ page }) => {
  await mountFixture(page);
  const prevented = (selector: string) => page.locator(selector).evaluate(node => {
    const event = new MouseEvent('contextmenu', { bubbles: true, cancelable: true });
    node.dispatchEvent(event);
    return event.defaultPrevented;
  });
  expect(await prevented('.statusbar')).toBe(true);
  expect(await prevented('input[aria-label="Filter expanded tree"]')).toBe(false);
});

test('returning to a failed console keeps the caret', async ({ page }) => {
  await mountFixture(page, { holdQuery: true });
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  const sql = 'SELECT bad;\nSELECT 2;';
  const savedTab = (title: string) => page.evaluate(name =>
    JSON.parse(localStorage.getItem('rowquill.fixture.workspace') ?? 'null')?.tabs.find((tab: { title: string }) => tab.title === name), title);
  const savedOffset = async (title: string) => (await savedTab(title))?.selection.focusUtf16;
  const isAtEnd = async (title: string) => {
    const tab = await savedTab(title);
    return tab?.text.endsWith('SELECT 2;') && tab.selection.focusUtf16 === tab.text.length;
  };
  // Monaco on macOS binds document start/end to Cmd+Up/Down, not Cmd+Home/End.
  const [toStart, toEnd] = process.platform === 'darwin' ? ['Meta+ArrowUp', 'Meta+ArrowDown'] : ['Control+Home', 'Control+End'];
  const fail = async (title: string) => {
    await editor.press('ControlOrMeta+a');
    await page.keyboard.insertText(sql);
    await editor.press(toStart);
    await page.getByRole('button', { name: /^Run (Ctrl|Cmd)\+Enter$/ }).click();
    await expect(page.getByText('Waiting for rows…')).toBeVisible();
    await page.evaluate(() => {
      const fixture = (window as unknown as { __rowquillFixture: { finishQuery(status: string, options: unknown): void }}).__rowquillFixture;
      fixture.finishQuery('failed', { error: { code: 'query', message: 'bad', retryable: false, sqlPosition: 7 } });
    });
    await expect.poll(() => savedOffset(title)).toBe(7);
    await editor.press(toEnd);
    await expect.poll(() => isAtEnd(title)).toBe(true);
  };
  await fail('Console 1');
  await page.getByRole('button', { name: 'New console' }).click();
  await fail('Console 2');
  for (const title of ['Console 1', 'Console 2', 'Console 1', 'Console 2']) {
    await page.getByRole('tab', { name: new RegExp(title) }).click();
    await expect(page.locator('.squiggly-error').first()).toBeVisible();
    // The visible Monaco caret must still be on the second line after remount.
    await editor.focus();
    await expect.poll(async () => {
      return page.locator('.monaco-editor .cursor').first().evaluate(cursor => parseInt((cursor as HTMLElement).style.top, 10));
    }).toBeGreaterThan(0);
    await expect.poll(() => isAtEnd(title)).toBe(true);
  }
});

test('asks before losing SQL when the workspace could not be restored', async ({ page }) => {
  await mountFixture(page, { failRestore: true });
  const answer: string[] = [];
  let accept = false;
  page.on('dialog', dialog => {
    answer.push(dialog.message());
    void (accept ? dialog.accept() : dialog.dismiss());
  });
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText('SELECT 42 -- unsaved');
  await closeWindow(page);
  expect(answer).toEqual(['RowQuill could not restore the saved workspace, so these tabs will not be saved. Close and lose unsaved SQL?']);
  expect(await invocations(page)).not.toContain('plugin:window|destroy');
  accept = true;
  await closeWindow(page);
  expect(await invocations(page)).toContain('plugin:window|destroy');
  expect(await invocations(page)).not.toContain('save_workspace');
});

test('closes without a prompt when failed restore leaves no edited SQL', async ({ page }) => {
  await mountFixture(page, { failRestore: true });
  const messages = answerPrompts(page, false);
  await expect(page.getByRole('textbox', { name: 'SQL editor input' })).toBeVisible();
  await closeWindow(page);
  expect(messages).toEqual([]);
  expect(await invocations(page)).toContain('plugin:window|destroy');
});

test('waits for saved bindings before editing keyboard shortcuts', async ({ page }) => {
  await mountFixture(page, { holdSettings: true });
  await page.locator('summary[aria-label="Settings"]').click();
  await page.getByRole('button', { name: 'Keyboard shortcuts' }).click();
  const shortcuts = page.getByRole('dialog', { name: 'Keyboard shortcuts' });
  await expect(shortcuts).toHaveCount(0);
  await page.evaluate(() => {
    const fixture = (window as unknown as { __rowquillFixture: { releaseSettings(value: unknown): void } }).__rowquillFixture;
    fixture.releaseSettings({ snippets: [], bookmarks: [], keymap: { run: 'Ctrl+Alt+F8' } });
  });
  await expect(shortcuts).toBeVisible();
  await expect(shortcuts.getByLabel('Shortcut for Run statement')).toHaveValue(/F8/);
  await shortcuts.getByRole('button', { name: 'Save shortcuts' }).click();
  await expect.poll(() => page.evaluate(() => localStorage.getItem('rowquill.fixture.productivity'))).toContain('Ctrl+Alt+F8');
});
