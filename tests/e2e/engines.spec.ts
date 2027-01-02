import { expect, test } from '@playwright/test';
import { mountFixture } from './mvpFixture';

test('M04 keeps advice tied to the selected plan SQL and opens only an index draft', async ({ page }) => {
  await mountFixture(page);
  await page.evaluate(() => {
    const host = window as unknown as { __TAURI_INTERNALS__: { invoke(command: string, args: unknown): Promise<unknown> } };
    const invoke = host.__TAURI_INTERNALS__.invoke;
    const sql = 'CREATE INDEX "orders_customer_idx" ON "public"."orders" ("customer_id");';
    const root = { nodeType: 'Seq Scan', relationName: 'orders', schemaName: 'public', alias: 'orders', totalCost: 42, children: [] };
    host.__TAURI_INTERNALS__.invoke = (command, args) => {
      if (command === 'explain_query') return Promise.resolve({ sessionStatus: 'idle', analyzed: false, root });
      if (command === 'advise_plan_indexes' || command === 'open_index_advice_draft') {
        const { request, candidateSql } = args as { request: { connectionId: string; sql: string }; candidateSql?: string };
        if (!request.sql.includes('customer_id = 7')) throw new Error('Expected the baseline plan SQL.');
        if (command === 'open_index_advice_draft') {
          if (candidateSql !== sql) throw new Error('Expected the reviewed candidate.');
          return Promise.resolve(sql);
        }
        return Promise.resolve({ limitations: [], candidates: [{
          table: { kind: 'table', connectionId: request.connectionId, schema: 'public', database: 'postgres', name: 'orders' },
          columns: ['customer_id'], predicateColumns: [{ kind: 'Equality', column: 'customer_id' }],
          scan: root.nodeType, totalCost: root.totalCost, indexes: [], sql,
          benefit: 'The index can support row lookup.', writeCost: 'The index uses storage and adds write maintenance.',
        }] });
      }
      return invoke(command, args);
    };
  });
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText('SELECT * FROM orders WHERE customer_id = 7;');
  await page.getByText('SQL tools', { exact: true }).click();
  await page.getByRole('button', { name: 'Explain', exact: true }).click();
  const plan = page.getByRole('region', { name: 'Execution plan' });
  await expect(plan).toBeVisible();
  await plan.getByRole('button', { name: 'Save plan' }).click();
  await expect(plan.getByRole('status')).toHaveText('Plan saved.');
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText('SELECT 1;');
  await plan.getByRole('button', { name: 'Advice' }).click();
  const advice = plan.getByRole('region', { name: 'Index advice' });
  await expect(advice).toContainText('The selected plan uses different SQL from the editor');
  await expect(advice).toContainText('Seq Scan');
  await expect(advice).toContainText('Equality');
  await expect(advice.getByLabel('Index SQL')).toContainText('CREATE INDEX');
  await advice.getByRole('button', { name: 'Open index draft' }).click();
  await expect(page.getByRole('tab', { name: /Index draft · orders/ })).toBeVisible();
  await expect(page.getByRole('region', { name: 'SQL editor' })).toContainText('CREATE INDEX');
});

test('S02 keeps a changed fingerprint untrusted until the new test is accepted', async ({ page }) => {
  await mountFixture(page, { environment: 'production', safetyFixture: true });
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  await page.getByRole('button', { name: 'Production locked' }).click();
  const dialog = page.getByRole('dialog', { name: 'Connection safety' });
  await expect(dialog.getByText('Target not yet confirmed')).toBeVisible();
  const testTarget = dialog.getByRole('button', { name: 'Test target' });
  const trust = dialog.getByRole('button', { name: 'Trust tested target' });
  await expect(trust).toBeDisabled();
  await testTarget.click();
  await expect(trust).toBeEnabled();
  await trust.click();
  await expect(dialog.getByText('Verified target', { exact: true })).toBeVisible();
  await page.evaluate(() => (window as unknown as { __rowquillFixture: { replaceTarget(limited: boolean): void } }).__rowquillFixture.replaceTarget(true));
  await testTarget.click();
  await expect(dialog.getByText('Target changed', { exact: true })).toBeVisible();
  await expect(dialog.getByText('Server or file identity')).toBeVisible();
  await expect(dialog.getByText(/did not provide a physical identifier/)).toBeVisible();
  await expect(dialog.getByRole('button', { name: 'Unlock production' })).toBeDisabled();
  await trust.click();
  await expect(dialog.getByText('Limited verification', { exact: true })).toBeVisible();
});

test('S01 counts down the effective script deadline and distinguishes cancellation', async ({ page }) => {
  await mountFixture(page, { holdQuery: true });
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText('SELECT 1; SELECT 2;');
  await editor.press('ControlOrMeta+Shift+Enter');
  const countdown = page.locator('.query-countdown');
  await expect(countdown).toHaveAttribute('title', 'Query time limit is 120 seconds.');
  await expect(countdown).toHaveText(/1:5[6-8] of 2:00 left/);
  await page.evaluate(() => {
    (window as unknown as { __rowquillFixture: { finishQuery(status: string, payload?: unknown): void } }).__rowquillFixture.finishQuery('failed', {
      sessionClosed: true, sessionStatus: 'disconnected', error: { code: 'timeout', message: 'The query exceeded its 120-second time limit.', retryable: true },
    });
  });
  await expect(countdown).toHaveCount(0);
  const results = page.getByRole('region', { name: 'Query results' });
  await expect(results).toContainText('The query exceeded its 120-second time limit.');
  await editor.press('ControlOrMeta+Shift+Enter');
  await expect(countdown).toBeVisible();
  await page.getByRole('button', { name: 'Cancel' }).click();
  await expect(countdown).toHaveCount(0);
  await expect(results).toContainText('Query cancelled');
  await expect(results).not.toContainText('time limit');
});

test('S01 applies a changed timeout after the transaction ends and the console reconnects', async ({ page }) => {
  await mountFixture(page, { holdQuery: true });
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local PostgreSQL / postgres' });
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  const countdown = page.getByRole('timer', { name: 'Query time remaining' });
  async function run(sql: string) {
    await editor.press('ControlOrMeta+a');
    await page.keyboard.insertText(sql);
    await editor.press('ControlOrMeta+Enter');
    await expect(countdown).toBeVisible();
  }
  async function finish(sessionStatus: 'inTransaction' | 'idle') {
    await page.evaluate(sessionStatus => {
      (window as unknown as { __rowquillFixture: { finishQuery(status: string, payload?: unknown): void } }).__rowquillFixture.finishQuery('succeeded', { sessionStatus });
    }, sessionStatus);
    await expect(countdown).toHaveCount(0);
  }
  async function editTimeout() {
    await page.getByRole('treeitem', { name: 'Local PostgreSQL' }).press('Shift+F10');
    await page.getByRole('button', { name: 'Edit connection' }).press('Enter');
    const dialog = page.getByRole('dialog', { name: 'Edit connection' });
    await dialog.getByLabel('Query timeout (seconds)').fill('10');
    await dialog.getByRole('button', { name: 'Save connection' }).click();
    return dialog;
  }
  await run('BEGIN;');
  await finish('inTransaction');
  const blocked = await editTimeout();
  await expect(blocked.getByRole('alert')).toContainText('Commit or roll back open transactions before changing this connection.');
  await blocked.getByRole('button', { name: 'Cancel', exact: true }).click();
  await run('ROLLBACK;');
  await finish('idle');
  const saved = await editTimeout();
  await expect(saved).toBeHidden();
  await run('SELECT 1;');
  await expect(countdown).toHaveAttribute('title', 'Query time limit is 10 seconds.');
});

test('keeps MySQL and SQLite consoles and capabilities separate in one workspace', async ({ page }) => {
  await mountFixture(page, { empty: true });
  await page.getByRole('button', { name: 'New connection' }).first().click();
  const dialog = page.getByRole('dialog', { name: 'New connection' });
  await dialog.getByLabel('Database engine').selectOption('mysql');
  await expect(dialog.getByLabel('Port')).toHaveValue('3306');
  await expect(dialog.getByText('Connect through SSH')).toHaveCount(0);
  await dialog.getByLabel('Database', { exact: true }).fill('sales');
  await dialog.getByLabel('User', { exact: true }).fill('rowquill');
  await dialog.getByRole('button', { name: 'Test connection' }).click();
  await expect(dialog.getByText(/sales · MySQL 8\.4/)).toBeVisible();
  await dialog.getByRole('button', { name: 'Save connection' }).click();
  await expect(dialog).toBeHidden();

  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  const results = page.getByRole('region', { name: 'Query results' });
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText('SELECT 1 AS mysql_result;');
  await editor.press('ControlOrMeta+Enter');
  await expect(results.getByRole('gridcell', { name: '9223372036854775807', exact: true })).toBeVisible();
  await expect(page.getByRole('contentinfo')).toContainText('MySQL');
  await page.getByText('SQL tools', { exact: true }).click();
  await expect(page.getByRole('button', { name: /Inspect SQL/ })).toBeEnabled();
  await expect(page.getByRole('button', { name: /Rename SQL symbol/ })).toHaveCount(0);
  await page.getByRole('button', { name: /Run entire script/ }).click();
  const calls = () => page.evaluate(() => (window as unknown as { __rowquillFixture: { engineCalls: string[] } }).__rowquillFixture.engineCalls);
  await expect.poll(calls).toContain('run script');
  await page.getByText('SQL tools', { exact: true }).click();
  const explain = page.getByRole('button', { name: 'Explain', exact: true });
  const analyze = page.getByRole('button', { name: 'Explain analyze…' });
  await expect(analyze).toBeEnabled();
  await explain.click();
  await expect(page.getByRole('region', { name: 'Execution plan' })).toBeVisible();
  expect((await calls()).at(-1)).toBe('resolve mysql');

  await page.keyboard.press('ControlOrMeta+t');
  await page.getByRole('button', { name: 'New connection' }).click();
  await dialog.getByLabel('Database engine').selectOption('sqlite');
  await expect(dialog.getByLabel('Host')).toHaveCount(0);
  await expect(dialog.getByLabel('Password', { exact: true })).toHaveCount(0);
  await dialog.getByRole('button', { name: 'Choose SQLite file' }).click();
  await expect(dialog.getByLabel('SQLite database file')).toHaveValue('C:\\fixtures\\orders.sqlite');
  await dialog.getByRole('button', { name: 'Save connection' }).click();
  await expect(page.getByRole('contentinfo')).toContainText('SQLite');
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText('SELECT 2 AS sqlite_result;');
  await editor.press('ControlOrMeta+Enter');
  await expect(results.getByRole('gridcell', { name: '9223372036854775807', exact: true })).toBeVisible();
  await page.getByText('SQL tools', { exact: true }).click();
  await expect(analyze).toBeDisabled();
  await explain.click();
  await expect(page.getByRole('region', { name: 'Execution plan' })).toBeVisible();
  await page.getByRole('tab', { name: /Console 1/ }).click();
  await expect(page.getByRole('contentinfo')).toContainText('MySQL');
  await expect(editor).toHaveValue(/mysql_result/);
  await page.getByRole('button', { name: 'Results', exact: true }).click();
  await expect(results.getByRole('gridcell', { name: '9223372036854775807', exact: true })).toBeVisible();

  await page.getByRole('treeitem', { name: 'Local MySQL' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'sales' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'orders' }).press('Enter');
  await expect(page.getByRole('grid', { name: 'Table data grid' })).toBeVisible();
  const insert = page.getByRole('button', { name: 'Insert row' });
  await expect(insert).toBeEnabled();
  await insert.click();
  await expect(page.getByText('Choose values or leave fields to database defaults.')).toBeVisible();
  await page.getByRole('dialog', { name: 'Insert row' }).getByRole('button', { name: 'Cancel' }).click();
  const grid = page.getByRole('grid', { name: 'Table data grid' });
  await grid.getByRole('gridcell', { name: 'Sài Gòn' }).dblclick();
  await page.getByRole('textbox', { name: 'Value', exact: true }).fill('Hà Nội');
  await page.getByRole('button', { name: 'Stage change' }).click();
  await page.getByRole('button', { name: 'Review 1 change' }).click();
  await page.getByRole('button', { name: 'Apply transaction' }).click();
  await expect(page.getByText('Saved 1 change')).toBeVisible();
  const edits = await page.evaluate(() => (window as unknown as { __rowquillFixture: { tableEdits: unknown[] } }).__rowquillFixture.tableEdits);
  expect(edits).toEqual([expect.objectContaining({ operations: [
    { kind: 'update', identity: { originalPk: ['9223372036854775807'], rowVersion: '12' }, values: { customer: 'Hà Nội' } },
  ] })]);
  await expect(grid.getByRole('gridcell', { name: 'Hà Nội' })).toBeVisible();
});

test('runs the first MySQL statement at the caret when only the session can place a backslash', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('rowquill.fixture.profiles', JSON.stringify([{
    id: '0b553091-a991-4c12-9a0a-5101cd730f88', label: 'Local MySQL', host: 'localhost', user: 'root', database: 'sales', port: 3306,
    engine: 'mysql', environment: 'local', tls: { mode: 'verifyFull' }, saveHistory: true,
  }])));
  await mountFixture(page);
  await page.getByRole('combobox', { name: 'Console connection' }).selectOption({ label: 'Local MySQL / sales' });
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  await editor.press('ControlOrMeta+a');
  await page.keyboard.insertText("SELECT 'a\\'; b';");
  await editor.press('ControlOrMeta+Enter');
  const grid = page.getByRole('grid', { name: 'Query result grid' });
  await expect(grid.getByRole('gridcell', { name: 'Sài Gòn' })).toBeVisible();
  await editor.press('ControlOrMeta+Enter');
  const fixture = () => page.evaluate(() => {
    const { invocations, queryRequests } = (window as unknown as { __rowquillFixture: { invocations: string[]; queryRequests: { sql: string }[] } }).__rowquillFixture;
    return { opened: invocations.filter(call => call === 'open_session').length, sql: queryRequests.map(request => request.sql) };
  });
  await expect.poll(fixture).toEqual({ opened: 1, sql: ["SELECT 'a\\'; b';", "SELECT 'a\\'; b';"] });
});
