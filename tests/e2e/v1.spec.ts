import { expect, test } from '@playwright/test';
import { mountFixture } from './mvpFixture';
import type { SessionStatus, TxEvent } from '../../src/ipc/contracts';

type FixtureEvent = Omit<TxEvent, 'sessionId' | 'elapsedMs'>;

async function finishTransaction(page: import('@playwright/test').Page, sessionStatus: SessionStatus, events: FixtureEvent[], sessionClosed = false) {
  await page.evaluate(({ sessionStatus, events, sessionClosed }) => {
    (window as unknown as { __rowquillFixture: { finishQuery(status: string, payload?: unknown): void } }).__rowquillFixture.finishQuery('succeeded', {
      sessionStatus, sessionClosed, transactions: events.map(event => ({ ...event, elapsedMs: 3 })),
    });
  }, { sessionStatus, events, sessionClosed });
}

test('S07 shows transaction events in order and resets the timeline on reconnect', async ({ page }) => {
  await mountFixture(page, { holdQuery: true });
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText('BEGIN; SAVEPOINT private_savepoint;');
  await editor.press('ControlOrMeta+Shift+Enter');
  await expect(page.locator('.query-countdown')).toBeVisible();
  const begin: FixtureEvent = { sequence: 1, kind: 'begin', outcome: 'succeeded', status: 'inTransaction' };
  await finishTransaction(page, 'unknown', [
    begin, begin,
    { sequence: 2, kind: 'savepoint', outcome: 'succeeded', status: 'inTransaction' },
    { sequence: 3, kind: 'statement', outcome: 'failed', status: 'failedTransaction' },
    { sequence: 4, kind: 'rollbackTo', outcome: 'succeeded', status: 'inTransaction' },
    { sequence: 5, kind: 'implicitEnd', outcome: 'succeeded', status: 'idle' },
    { sequence: 6, kind: 'commit', outcome: 'unknown', status: 'unknown' },
  ], true);
  await page.getByText('Transaction timeline', { exact: true }).click();
  const timeline = page.getByRole('region', { name: 'Transaction timeline' });
  await expect(timeline.getByRole('listitem')).toHaveCount(6);
  await expect(timeline.getByRole('listitem').nth(2)).toContainText('Rollback required');
  await expect(timeline.getByRole('listitem').nth(3)).toContainText('Rollback to savepoint');
  await expect(timeline.getByRole('listitem').nth(4)).toContainText('Implicit transaction end');
  await expect(timeline).toContainText('Verify the database before retrying the commit.');
  await expect(timeline).not.toContainText('private_savepoint');
  await editor.press('ControlOrMeta+Shift+Enter');
  await expect(page.locator('.query-countdown')).toBeVisible();
  await page.getByText('Transaction timeline', { exact: true }).click();
  await expect(timeline).toContainText('No transaction events in this session.');
  await finishTransaction(page, 'inTransaction', [begin]);
  await expect(timeline.getByRole('listitem')).toHaveCount(1);
});

test('S08 warns once on a hidden tab, snoozes, and clears after rollback', async ({ page }) => {
  await page.clock.install();
  await mountFixture(page, { holdQuery: true });
  await page.evaluate(() => {
    // Monaco retrieves the measures it just recorded. Playwright's clock drops those entries.
    const measure = performance.measure.bind(performance);
    const entries = new Map<string, PerformanceMeasure>();
    performance.measure = (name, start, end) => {
      const entry = measure(name, start, end);
      entries.set(name, entry);
      return entry;
    };
    performance.getEntriesByName = name => {
      const entry = entries.get(name);
      return entry ? [entry] : [];
    };
  });
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText('BEGIN;');
  await editor.press('ControlOrMeta+Enter');
  await expect(page.locator('.query-countdown')).toBeVisible();
  const warning = page.getByRole('alert').filter({ hasText: 'An idle transaction needs attention in Console 1.' });
  await page.clock.fastForward(300_000);
  await expect(warning).toHaveCount(0);
  await page.clock.pauseAt(new Date(await page.evaluate(() => Date.now() + 1_000)));
  await finishTransaction(page, 'inTransaction', [{ sequence: 1, kind: 'begin', outcome: 'succeeded', status: 'inTransaction' }]);
  await expect(page.locator('.query-countdown')).toHaveCount(0);
  await page.keyboard.press('ControlOrMeta+t');
  await expect(page.getByRole('tab', { name: 'Console 2' })).toHaveAttribute('aria-selected', 'true');
  await page.clock.fastForward(299_000);
  await expect(warning).toHaveCount(0);
  await page.clock.fastForward(1_000);
  await expect(warning).toHaveCount(1);
  await expect(page.getByRole('tab', { name: /Console 1/ }).getByLabel('Idle transaction')).toBeVisible();
  await warning.getByRole('button', { name: 'Snooze once' }).click();
  await expect(warning).toHaveCount(0);
  await page.clock.fastForward(300_000);
  await expect(warning).toHaveCount(1);
  await expect(warning.getByRole('button', { name: 'Snooze once' })).toHaveCount(0);
  await warning.getByRole('button', { name: 'Return to console' }).click();
  await expect(page.getByRole('tab', { name: /Console 1/ })).toHaveAttribute('aria-selected', 'true');
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText('ROLLBACK;');
  await editor.press('ControlOrMeta+Enter');
  await expect(page.locator('.query-countdown')).toBeVisible();
  await page.getByRole('tab', { name: 'Console 2' }).click();
  await finishTransaction(page, 'idle', [{ sequence: 2, kind: 'rollback', outcome: 'succeeded', status: 'idle' }]);
  await page.clock.fastForward(300_000);
  await expect(warning).toHaveCount(0);
});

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
