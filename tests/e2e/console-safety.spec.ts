import { expect, test, type Page } from '@playwright/test';
import { mountFixture } from './mvpFixture';

async function consoleWithSql(page: Page, sql: string) {
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText(sql);
}

const invocations = (page: Page) => page.evaluate(() =>
  (window as unknown as { __rowquillFixture: { invocations: string[] } }).__rowquillFixture.invocations);
const queryRequests = (page: Page) => page.evaluate(() =>
  (window as unknown as { __rowquillFixture: { queryRequests: { sql: string; dangerConfirmed?: boolean }[] } }).__rowquillFixture.queryRequests);

test('production confirmation happens before opening a session and applies to one run', async ({ page }) => {
  await mountFixture(page, { environment: 'production' });
  await consoleWithSql(page, 'DELETE FROM orders');
  const messages: string[] = [];
  let accept = false;
  page.on('dialog', dialog => {
    messages.push(dialog.message());
    void (accept ? dialog.accept() : dialog.dismiss());
  });
  const run = page.getByRole('button', { name: /^Run / });
  await run.click();
  await expect.poll(() => messages.length).toBe(1);
  expect(messages[0]).toContain('DELETE without WHERE');
  expect(await invocations(page)).not.toContain('open_session');
  expect(await invocations(page)).not.toContain('start_query');
  accept = true;
  await run.click();
  await expect.poll(() => invocations(page)).toContain('start_query');
  await expect(run).toBeEnabled();
  accept = false;
  await run.click();
  await expect.poll(() => messages.length).toBe(3);
  expect((await invocations(page)).filter(command => command === 'start_query')).toHaveLength(1);
  expect(await queryRequests(page)).toEqual([{ sql: 'DELETE FROM orders', dangerConfirmed: true }]);
});

test('read-only belongs to one console, keeps its editor editable and survives reload', async ({ page }) => {
  await mountFixture(page);
  await consoleWithSql(page, 'SELECT 1');
  const run = page.getByRole('button', { name: /^Run / });
  await run.click();
  await expect.poll(() => invocations(page)).toContain('start_query');
  const toggle = page.getByRole('button', { name: 'Read-only console' });
  await toggle.click();
  await expect.poll(() => invocations(page)).toContain('close_session');
  await expect(toggle).toHaveAttribute('aria-pressed', 'true');
  await consoleWithSql(page, 'SELECT 2');
  await expect(page.getByRole('region', { name: 'SQL editor' })).toContainText('SELECT 2');
  await run.click();
  await expect.poll(() => page.evaluate(() =>
    (window as unknown as { __rowquillFixture: { openedReadOnly: boolean[] } }).__rowquillFixture.openedReadOnly)).toEqual([false, true]);
  await page.getByRole('button', { name: 'New console' }).click();
  await expect(toggle).toHaveAttribute('aria-pressed', 'false');
  await page.getByRole('tab', { name: /Console 1/ }).click();
  await expect(toggle).toHaveAttribute('aria-pressed', 'true');
  // An earlier save may already hold the read-only tab, so wait until it is saved as the active one.
  await expect.poll(() => page.evaluate(() => {
    const saved = JSON.parse(localStorage.getItem('rowquill.fixture.workspace') ?? 'null') as { activeId: string; tabs: { id: string; readOnly?: boolean }[] } | null;
    return saved?.tabs.find(tab => tab.id === saved.activeId)?.readOnly;
  })).toBe(true);
  await page.reload();
  await expect(toggle).toHaveAttribute('aria-pressed', 'true');
});

test('only the selected SQL is checked until the entire production script is run', async ({ page }) => {
  await mountFixture(page, { environment: 'production' });
  await consoleWithSql(page, 'SELECT 1;\nDELETE FROM orders;');
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  // Collapse Select All to the start on every platform.
  await editor.press('ControlOrMeta+a');
  await editor.press('ArrowLeft');
  await editor.press('Shift+End');
  const messages: string[] = [];
  page.on('dialog', dialog => {
    messages.push(dialog.message());
    void dialog.dismiss();
  });
  await editor.press('ControlOrMeta+Enter');
  await expect.poll(() => queryRequests(page)).toEqual([{ sql: 'SELECT 1;', dangerConfirmed: false }]);
  expect(messages).toEqual([]);
  await expect(page.getByRole('button', { name: /^Run / })).toBeEnabled();
  await editor.press('ControlOrMeta+Shift+Enter');
  await expect.poll(() => messages.length).toBe(1);
  expect(messages[0]).toContain('DELETE without WHERE');
  expect(await queryRequests(page)).toHaveLength(1);
});
