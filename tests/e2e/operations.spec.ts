import { expect, test } from '@playwright/test';
import { installClock, mountFixture } from './mvpFixture';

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

type Page = import('@playwright/test').Page;
interface RefreshFixture {
  trustTarget(): void;
  setRefresh(next: { rows?: string[][]; failing?: string[]; hold?: boolean }): void;
  finishRefresh(): void;
  refreshLog(): { sources: string[]; most: number; active: number };
}
const refreshFixture = (page: Page, run: (fixture: RefreshFixture) => unknown) =>
  page.evaluate(`(${run.toString()})(window.__rowquillFixture)`) as Promise<ReturnType<RefreshFixture['refreshLog']>>;
const log = (page: Page) => refreshFixture(page, fixture => fixture.refreshLog());

const refreshMenu = (page: Page) => page.locator('summary[aria-label="Auto refresh"]');
async function openRefresh(page: Page) {
  const controls = page.getByRole('group', { name: 'Auto refresh' });
  if (!await controls.isVisible()) await refreshMenu(page).click();
  return controls;
}
async function refreshAction(page: Page, name: string) {
  await (await openRefresh(page)).getByRole('button', { name }).click();
}

async function consoleQuery(page: Page, sql: string, connection = 'Local PostgreSQL') {
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: `${connection} / postgres` });
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText(sql);
  return editor;
}

test('A07 waits for a slow refresh, keeps the view and the last good rows, and pauses after three failures', async ({ page }) => {
  await installClock(page);
  await mountFixture(page);
  await refreshFixture(page, fixture => fixture.trustTarget());
  await consoleQuery(page, 'SELECT n, customer FROM orders');
  await refreshAction(page, 'Refresh now');
  await expect(page.getByRole('gridcell', { name: 'Hanoi' })).toBeVisible();
  await page.getByRole('button', { name: 'Filter customer' }).click();
  const filter = page.getByRole('dialog', { name: 'Column filter' });
  await filter.getByRole('checkbox', { name: 'Hue' }).check();
  await filter.getByRole('button', { name: 'Apply column filter' }).click();
  await page.getByRole('tab', { name: 'Chart', exact: true }).click();
  await page.getByRole('combobox', { name: 'Chart type' }).selectOption('bar');

  await refreshFixture(page, fixture => fixture.setRefresh({ hold: true, rows: [['1', 'Hanoi'], ['7', 'Hue']] }));
  await refreshAction(page, 'Start refresh');
  await expect.poll(async () => (await log(page)).active).toBe(1);
  await page.clock.runFor(8_000);
  expect(await log(page)).toMatchObject({ active: 1, most: 1 });
  await refreshFixture(page, fixture => { fixture.setRefresh({ hold: false }); fixture.finishRefresh(); });
  await expect(refreshMenu(page)).toContainText('Next refresh');
  await expect(page.getByRole('combobox', { name: 'Chart type' })).toHaveValue('bar');
  await page.getByText('Chart data', { exact: true }).first().click();
  await expect(page.getByRole('table', { name: 'Chart data' }).getByRole('row')).toHaveCount(2);
  await expect(page.getByRole('table', { name: 'Chart data' })).toContainText('7');
  const before = (await log(page)).sources.length;
  await page.clock.runFor(2_500);
  expect((await log(page)).sources).toHaveLength(before);
  await page.clock.runFor(2_700);
  await expect.poll(async () => (await log(page)).sources.length).toBe(before + 1);

  await refreshFixture(page, fixture => fixture.setRefresh({ failing: ['console'] }));
  for (let failure = 1; failure <= 3; failure++) {
    await page.clock.runFor(5_100);
    await expect.poll(async () => (await log(page)).sources.length).toBe(before + 1 + failure);
  }
  await expect(refreshMenu(page)).toContainText('Refresh paused');
  await expect(page.locator('.refresh-error')).toContainText('Showing the last successful result.');
  await expect(page.getByRole('table', { name: 'Chart data' })).toContainText('7');
  await page.clock.runFor(60_000);
  expect((await log(page)).sources).toHaveLength(before + 4);
});

test('A07 drops a cancelled read, stops when the SQL or visibility changes and refuses writes', async ({ page }) => {
  await installClock(page);
  await mountFixture(page, { environment: 'production' });
  const editor = await consoleQuery(page, 'DELETE FROM orders');
  await refreshAction(page, 'Refresh now');
  await expect(page.locator('.refresh-error')).toContainText('Verify the connection target');
  await refreshFixture(page, fixture => fixture.trustTarget());
  await refreshAction(page, 'Refresh now');
  await expect(page.locator('.refresh-error')).toContainText('Refresh requires one read-only SELECT');
  expect((await log(page)).sources).toEqual([]);
  const controls = await openRefresh(page);
  await expect(controls.getByRole('option', { name: '5 seconds' })).toHaveCount(0);
  await controls.getByRole('combobox', { name: 'Refresh interval' }).selectOption('custom');
  await controls.getByRole('spinbutton').fill('29');
  await expect(controls.getByRole('button', { name: /^(Start|Resume) refresh$/ })).toBeDisabled();
  await controls.getByRole('spinbutton').fill('30');

  await consoleQuery(page, 'SELECT 1');
  await refreshFixture(page, fixture => fixture.setRefresh({ hold: true, rows: [['9', 'Late']] }));
  await refreshAction(page, 'Start refresh');
  await expect.poll(async () => (await log(page)).active).toBe(1);
  await refreshAction(page, 'Stop refresh');
  await expect.poll(async () => (await log(page)).active).toBe(0);
  await expect(page.getByRole('gridcell', { name: 'Late' })).toHaveCount(0);

  await refreshFixture(page, fixture => fixture.setRefresh({ hold: false }));
  await refreshAction(page, 'Start refresh');
  await expect(page.getByRole('gridcell', { name: 'Late' })).toBeVisible();
  const reads = (await log(page)).sources.length;
  await editor.press('ControlOrMeta+End');
  await page.keyboard.insertText(' ');
  await page.clock.runFor(31_000);
  expect((await log(page)).sources).toHaveLength(reads);
  await refreshAction(page, 'Start refresh');
  await expect.poll(async () => (await log(page)).sources.length).toBe(reads + 1);
  await page.evaluate(() => {
    Object.defineProperty(document, 'hidden', { configurable: true, value: true });
    document.dispatchEvent(new Event('visibilitychange'));
  });
  await page.clock.runFor(31_000);
  expect((await log(page)).sources).toHaveLength(reads + 1);
});

test('A08 pins up to 12 widgets, isolates failures and never runs after reopening', async ({ page }) => {
  await mountFixture(page, { extraLocal: true });
  await refreshFixture(page, fixture => fixture.trustTarget());
  const dashboards = page.getByRole('dialog', { name: 'Dashboards' });
  const widgets = dashboards.getByRole('article');
  async function pin(connection: string) {
    await consoleQuery(page, 'SELECT n, customer FROM orders', connection);
    await refreshAction(page, 'Refresh now');
    await expect(page.getByRole('gridcell', { name: 'Hanoi' })).toBeVisible();
    await page.getByRole('button', { name: 'Pin to dashboard' }).click();
  }
  await pin('Local PostgreSQL');
  await dashboards.getByRole('textbox', { name: 'New dashboard name' }).fill('Sales');
  await dashboards.getByRole('button', { name: 'Create dashboard' }).click();
  await dashboards.getByRole('button', { name: 'Save pinned widget' }).click();
  await expect(widgets).toHaveCount(1);
  await widgets.getByText('Widget settings').click();
  await widgets.getByRole('textbox', { name: 'Widget name' }).fill('A');
  await widgets.getByRole('combobox', { name: 'Width' }).selectOption('2');
  await widgets.getByRole('button', { name: 'Save widget' }).click();
  await expect(dashboards.getByRole('article', { name: 'A', exact: true })).toBeVisible();
  await dashboards.press('Escape');
  await pin('Second Local');
  await dashboards.getByRole('button', { name: 'Save pinned widget' }).click();
  await expect(widgets).toHaveCount(2);

  await refreshFixture(page, fixture => fixture.setRefresh({ failing: ['A'] }));
  await dashboards.getByRole('button', { name: 'Refresh all widgets' }).click();
  await expect(widgets.nth(0)).toContainText('Refresh could not read the result.');
  await expect(widgets.nth(1).getByRole('gridcell', { name: 'Hanoi' })).toBeVisible();
  await expect(widgets.nth(1)).toContainText('Last refresh');

  await page.evaluate(() => {
    const items = JSON.parse(localStorage.getItem('rowquill.fixture.dashboards')!) as { widgets: { id: string; name: string; profileId: string }[] }[];
    const [first] = items[0].widgets;
    items[0].widgets = Array.from({ length: 12 }, (_, index) => ({ ...first, id: crypto.randomUUID(), name: `W${index}`, profileId: index ? first.profileId : 'removed' }));
    localStorage.setItem('rowquill.fixture.dashboards', JSON.stringify(items));
  });
  await page.reload();
  await refreshFixture(page, fixture => fixture.trustTarget());
  await pin('Local PostgreSQL');
  const consoleReads = (await log(page)).sources.length;
  await expect(widgets).toHaveCount(12);
  await expect(dashboards.getByRole('button', { name: 'Save pinned widget' })).toBeDisabled();
  await expect(dashboards).toContainText('A dashboard can have up to 12 widgets.');
  await expect(widgets.nth(0)).toContainText('Relink this widget to a verified connection.');
  await expect(widgets.nth(0).getByRole('button', { name: 'Refresh widget' })).toBeDisabled();
  await expect(widgets.nth(1)).toContainText('Refresh to load data.');
  expect((await log(page)).sources).toHaveLength(consoleReads);
  await widgets.nth(0).getByText('Widget settings').click();
  await widgets.nth(0).getByRole('combobox', { name: 'Link connection' }).selectOption({ label: 'Second Local' });
  await widgets.nth(0).getByRole('button', { name: 'Relink widget' }).click();
  await expect(widgets.nth(0).getByRole('button', { name: 'Refresh widget' })).toBeEnabled();
  await dashboards.getByRole('button', { name: 'Refresh all widgets' }).click();
  await expect.poll(async () => (await log(page)).sources.length).toBe(consoleReads + 12);
  expect((await log(page)).most).toBeLessThanOrEqual(2);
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
