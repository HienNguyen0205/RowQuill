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
  (window as unknown as { __rowquillFixture: { queryRequests: { sql: string; reviewId?: string }[] } }).__rowquillFixture.queryRequests);

test('S03 revokes a window unlock for every console and rejects a reviewed write after expiry', async ({ page }) => {
  await mountFixture(page, { environment: 'production', safetyFixture: true });
  await consoleWithSql(page, 'DELETE FROM orders WHERE id <= 101');
  const run = page.getByRole('button', { name: /^Run / });
  await run.click();
  await expect(page.getByRole('region', { name: 'Query results' })).toContainText('Production is locked');
  await expect.poll(() => queryRequests(page)).toEqual([]);

  await page.getByRole('button', { name: 'Production locked' }).click();
  const settings = page.getByRole('dialog', { name: 'Connection safety' });
  await settings.getByRole('button', { name: 'Test target' }).click();
  await settings.getByRole('button', { name: 'Trust tested target' }).click();
  const unlock = settings.getByRole('button', { name: 'Unlock production' });
  await expect(unlock).toBeDisabled();
  await settings.getByLabel('Type the connection name to unlock').fill('Local PostgreSQL');
  await unlock.click();
  await settings.getByRole('button', { name: 'Close', exact: true }).last().click();
  await expect(page.getByRole('button', { name: 'Production unlocked' })).toBeVisible();

  await page.getByRole('button', { name: 'New console' }).click();
  await expect(page.getByRole('button', { name: 'Production unlocked' })).toBeVisible();
  await page.getByRole('tab', { name: /Console 1/ }).click();
  await run.click();
  const review = page.getByRole('dialog', { name: 'Review write' });
  await expect(review).toBeVisible();
  await page.evaluate(() => (window as unknown as { __rowquillFixture: { expireLease(): void } }).__rowquillFixture.expireLease());
  await review.getByRole('button', { name: 'Run SQL' }).click();
  await expect(page.getByRole('region', { name: 'Query results' })).toContainText('Production is locked');
  await expect(page.getByRole('button', { name: 'Production locked' })).toBeVisible();
  expect(await queryRequests(page)).toEqual([]);
});

test('S02 opens a new session on the next run after the target changed', async ({ page }) => {
  await mountFixture(page);
  await consoleWithSql(page, 'SELECT 1');
  const run = page.getByRole('button', { name: /^Run / });
  const opened = async () => (await invocations(page)).filter(name => name === 'open_session').length;
  await run.click();
  await expect.poll(() => queryRequests(page)).toHaveLength(1);
  await expect(run).toBeEnabled();
  await page.evaluate(() => (window as unknown as { __rowquillFixture: { replaceSessions(): void } }).__rowquillFixture.replaceSessions());
  await run.click();
  await expect(page.getByRole('region', { name: 'Query results' })).toContainText('The connection target changed.');
  expect(await opened()).toBe(1);
  await run.click();
  await expect.poll(() => queryRequests(page)).toHaveLength(2);
  expect(await opened()).toBe(2);
});

test('S06 production review allows one use and keeps the missing WHERE warning', async ({ page }) => {
  await mountFixture(page, { environment: 'production' });
  await consoleWithSql(page, 'DELETE FROM orders');
  const run = page.getByRole('button', { name: /^Run / });
  const review = page.getByRole('dialog', { name: 'Review write' });
  await run.click();
  await expect(review).toContainText('DELETE without WHERE');
  expect(await invocations(page)).toContain('open_session');
  expect(await invocations(page)).not.toContain('start_query');
  await review.getByRole('button', { name: 'Cancel' }).click();
  await run.click();
  await review.getByRole('button', { name: 'Run SQL' }).click();
  await expect(run).toBeEnabled();
  await run.click();
  await expect(review).toBeVisible();
  await review.press('Escape');
  await expect(review).toBeHidden();
  expect((await invocations(page)).filter(command => command === 'start_query')).toHaveLength(1);
  expect(await queryRequests(page)).toEqual([{ sql: 'DELETE FROM orders', reviewId: expect.any(String) }]);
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

test('S06 only the selected SQL is reviewed until the entire production script is selected', async ({ page }) => {
  await mountFixture(page, { environment: 'production' });
  await consoleWithSql(page, 'SELECT 1;\nDELETE FROM orders;');
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  // Collapse Select All to the start on every platform.
  await editor.press('ControlOrMeta+a');
  await editor.press('ArrowLeft');
  await editor.press('Shift+End');
  const review = page.getByRole('dialog', { name: 'Review write' });
  await editor.press('ControlOrMeta+Enter');
  await expect.poll(() => queryRequests(page)).toEqual([{ sql: 'SELECT 1;' }]);
  await expect(review).toBeHidden();
  await expect(page.getByRole('button', { name: /^Run / })).toBeEnabled();
  await editor.press('ControlOrMeta+Shift+Enter');
  await expect(review).toContainText('DELETE without WHERE');
  await expect(review).toContainText('Matched row count is unknown');
  expect(await queryRequests(page)).toHaveLength(1);
});

test('S05 previews 50 rows after parameters and leaves the data untouched on cancel', async ({ page }) => {
  await mountFixture(page, { environment: 'production' });
  await consoleWithSql(page, 'UPDATE orders SET status = :status WHERE id <= 101');
  await page.getByRole('button', { name: /^Run / }).click();
  const parameters = page.getByRole('dialog', { name: 'Query parameters' });
  await parameters.getByRole('textbox', { name: ':status' }).fill('sent');
  await parameters.getByRole('button', { name: 'Continue' }).click();
  const review = page.getByRole('dialog', { name: 'Review write' });
  await expect(review).toContainText('101 rows matched at preview time');
  await expect(review.getByRole('row')).toHaveCount(51);
  await expect(review.getByRole('columnheader', { name: 'Proposed status' })).toBeVisible();
  await expect(review.getByRole('cell', { name: 'sent' })).toHaveCount(50);
  expect(await queryRequests(page)).toEqual([]);
  await review.getByRole('button', { name: 'Cancel' }).click();
  await expect(review).toBeHidden();
  expect(await queryRequests(page)).toEqual([]);
});

test('S06 distinguishes equal, over-threshold and unknown counts and expires a review', async ({ page }) => {
  await mountFixture(page, { environment: 'production' });
  const run = page.getByRole('button', { name: /^Run / });
  const review = page.getByRole('dialog', { name: 'Review write' });
  for (const count of [100, 101]) {
    await consoleWithSql(page, `DELETE FROM orders WHERE id <= ${count}`);
    await run.click();
    await expect(review).toContainText(`${count} rows matched at preview time`);
    const warning = review.getByRole('alert');
    if (count > 100) await expect(warning).toHaveText('Matched rows exceed the configured threshold.');
    else await expect(warning).toHaveCount(0);
    await review.getByRole('button', { name: 'Cancel' }).click();
  }
  await page.evaluate(() => (window as unknown as { __rowquillFixture: { setReviewLifetime(ms: number): void } })
    .__rowquillFixture.setReviewLifetime(100));
  await consoleWithSql(page, 'DELETE FROM orders WHERE slow = 1');
  await run.click();
  await expect(review).toContainText('The preview read reached its time limit.');
  await expect(review).toContainText('Matched row count is unknown');
  await expect(review.getByRole('button', { name: 'Run SQL' })).toBeDisabled();
  expect(await queryRequests(page)).toEqual([]);
});
