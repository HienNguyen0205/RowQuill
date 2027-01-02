import { expect, test, type Page } from '@playwright/test';
import { mountFixture } from './mvpFixture';

type Call = { command: string; args: Record<string, unknown> };
interface ManagementHost {
  calls: Call[];
  answer(command: string): (value: unknown) => void;
}

/** Answers the named commands from `answers`. A `null` answer waits until the test settles it. */
async function mockCommands(page: Page, answers: Record<string, unknown>) {
  await page.evaluate(answers => {
    const host = window as unknown as { management: ManagementHost; __TAURI_INTERNALS__: { invoke(command: string, args: unknown): Promise<unknown> } };
    const original = host.__TAURI_INTERNALS__.invoke;
    const waiting = new Map<string, (value: unknown) => void>();
    host.management = { calls: [], answer: command => value => waiting.get(command)?.(value) };
    host.__TAURI_INTERNALS__.invoke = (command, args) => {
      if (!Object.hasOwn(answers, command)) return original(command, args);
      host.management.calls.push({ command, args: JSON.parse(JSON.stringify(args ?? {})) as Record<string, unknown> });
      const key = command === 'data_management_table' ? `${command}:${(args as { object: { name: string } }).object.name}` : command;
      const answer = answers[key] as { queue?: unknown[]; reject?: unknown } | null;
      if (answer === null) return new Promise(resolve => waiting.set(command, resolve));
      const value = answer?.queue ? answer.queue.shift() : answer;
      return (value as { reject?: unknown } | null)?.reject ? Promise.reject((value as { reject: unknown }).reject) : Promise.resolve(value);
    };
  }, answers);
}
const calls = (page: Page, command: string) => page.evaluate(command =>
  (window as unknown as { management: ManagementHost }).management.calls.filter(call => call.command === command).map(call => call.args), command);
const settle = (page: Page, command: string, value: unknown) => page.evaluate(([command, value]) =>
  (window as unknown as { management: ManagementHost }).management.answer(command as string)(value), [command, value]);

async function openTool(page: Page, name: string) {
  await page.locator('summary[aria-label="Tools"]').click();
  await page.getByRole('button', { name, exact: true }).press('Enter');
}
async function openOrders(page: Page) {
  await page.getByRole('treeitem', { name: 'Local PostgreSQL' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'public' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'orders' }).press('Enter');
  await expect(page.getByRole('gridcell').first()).toBeVisible();
}

const table = (name: string) => ({ connectionId: 'c46e1e9a', database: 'postgres', schema: 'public', kind: 'table', name });
const column = (name: string, dataType: string, nullable = false) => ({ name, dataType, nullable, defaultValue: null, special: null, collation: null });
const relation = (name: string, columns: unknown[], foreignKeys: unknown[] = []) =>
  ({ object: table(name), columns, primaryKey: ['n'], foreignKeys, definitions: {}, plainTable: true });

test('M05 reviews the scope, marks a shortened value and opens the filtered table', async ({ page }) => {
  await mountFixture(page, { dataTools: true });
  const step = { object: table('orders'), columns: ['customer'], primaryKey: [] };
  await mockCommands(page, {
    prepare_database_search: { id: 'search-1', tables: 1, columns: 1, production: false },
    run_database_search: { results: [{ step, count: 10_001, lowerBound: true, rows: [['x'.repeat(513)], ['100%'], [null]] }], errors: [], pending: [table('customers')] },
  });
  await openTool(page, 'Database search');
  const dialog = page.getByRole('dialog', { name: 'Database search' });
  await dialog.getByText('orders · 0').click();
  await expect(dialog.getByRole('button', { name: 'Review search scope' })).toBeDisabled();
  await dialog.getByRole('checkbox', { name: 'customer' }).check();
  await dialog.getByLabel('Match type').selectOption('contains');
  await dialog.getByLabel('Search value').fill('100%');
  await dialog.getByRole('button', { name: 'Review search scope' }).click();
  expect(await calls(page, 'prepare_database_search')).toMatchObject([{ request: { tables: [{ name: 'orders', columns: ['customer'] }], filter: { kind: 'contains', value: '100%' } } }]);
  // A changed filter needs a new review.
  await dialog.getByLabel('Search value').fill('100');
  await expect(dialog.getByRole('button', { name: 'Run reviewed search' })).toHaveCount(0);
  await dialog.getByLabel('Search value').fill('100%');
  await dialog.getByRole('button', { name: 'Review search scope' }).click();
  await dialog.getByRole('button', { name: 'Run reviewed search' }).click();
  await expect(dialog.getByRole('heading', { name: 'orders · ≥ 10001' })).toBeVisible();
  await expect(dialog.getByRole('cell', { name: `${'x'.repeat(512)}…`, exact: true })).toBeVisible();
  await expect(dialog.getByRole('cell', { name: 'NULL', exact: true })).toHaveCount(1);
  await expect(dialog.getByText('Tables not searched · customers')).toBeVisible();
  await dialog.getByRole('button', { name: 'Open filtered table' }).nth(1).click();
  await expect(dialog).toBeHidden();
  await expect(page.getByRole('tab', { name: /orders/ })).toBeVisible();
});

test('M06 generates parents first and imports one approved table at a time', async ({ page }) => {
  await mountFixture(page, { dataTools: true });
  const reference = { name: 'orders_customer', columns: ['customer'], target: table('customers'), targetColumns: ['n'], rules: '' };
  const sample = (name: string) => ({ object: table(name), columns: ['n'], rows: 10, sample: [['7'], [null]] });
  await mockCommands(page, {
    data_management_table: {},
    'data_management_table:orders': relation('orders', [column('n', 'bigint'), column('customer', 'bigint'), column('total', 'numeric(8,2)'), column('placed', 'timestamp with time zone'), column('paid', 'boolean')], [reference]),
    'data_management_table:customers': relation('customers', [column('n', 'bigint')]),
    preview_data_generator: { token: 'plan-1', seed: '42', version: 1, tables: [sample('customers'), sample('orders')], warningThreshold: null },
    apply_data_generator: { queue: [{ inserted: 10 }, { reject: { code: 'import_row', message: 'Row 4 was rejected.' } }] },
  });
  await openOrders(page);
  await openTool(page, 'Data generator');
  const dialog = page.getByRole('dialog', { name: 'Data Generator' });
  await expect(dialog.getByLabel('orders.total · Rule')).toHaveValue('integer');
  await expect(dialog.getByLabel('orders.placed · Rule')).toHaveValue('date');
  await expect(dialog.getByLabel('orders.paid · Maximum')).toHaveValue('1');
  await dialog.getByLabel('Additional table').selectOption('customers');
  await dialog.getByRole('button', { name: 'Add table' }).click();
  await dialog.getByRole('button', { name: 'Preview generated rows' }).click();
  const [{ seed, tables }] = await calls(page, 'preview_data_generator') as { seed: string; tables: { object: { name: string }; columns: unknown[] }[] }[];
  expect([seed, tables.map(item => item.object.name)]).toEqual(['42', ['orders', 'customers']]);
  expect(tables[0].columns).toContainEqual({ column: 'customer', rule: { kind: 'foreignKey' }, unique: false, nullPercent: 0 });
  await dialog.getByRole('button', { name: /Import generated rows into .*customers/ }).click();
  await expect(dialog.getByRole('status')).toContainText('10 rows imported');
  await dialog.getByRole('button', { name: /Import generated rows into .*orders/ }).click();
  // A failed table ends the plan, so the next attempt starts from a new preview.
  await expect(dialog.getByRole('alert')).toContainText('Row 4 was rejected.');
  await expect(dialog.getByRole('button', { name: /Import generated rows into/ })).toHaveCount(0);
  expect((await calls(page, 'apply_data_generator')).map(call => (call.table as { name: string }).name)).toEqual(['customers', 'orders']);
});

test('M07 transfers after approval and does not report rows when the commit is unknown', async ({ page }) => {
  await mountFixture(page, { dataTools: true, extraLocal: true });
  const columns = [column('n', 'bigint'), column('customer', 'text', true)];
  await mockCommands(page, {
    data_management_table: {},
    'data_management_table:orders': relation('orders', columns),
    'data_management_table:customers': relation('customers', [columns[0], column('customer', 'longtext', true)]),
    preview_data_transfer: { token: 'transfer-1', columns: ['n', 'customer'], rows: [['9223372036854775807', null]], warningThreshold: 100 },
    apply_data_transfer: null,
    data_transfer_progress: { status: 'running', read: 500, written: 300, rejected: 0 },
    cancel_data_transfer: undefined,
  });
  await openOrders(page);
  await openTool(page, 'Data transfer');
  const dialog = page.getByRole('dialog', { name: 'Data Transfer' });
  await dialog.getByLabel('Destination table').selectOption('customers');
  await expect(dialog.getByLabel('Map column customer')).toContainText('longtext');
  await dialog.getByLabel('Map column customer').selectOption('n');
  await expect(dialog.getByText('Map each destination column only once.')).toBeVisible();
  await expect(dialog.getByRole('button', { name: 'Preview transfer' })).toBeDisabled();
  await dialog.getByLabel('Map column customer').selectOption('customer');
  await dialog.getByRole('button', { name: 'Preview transfer' }).click();
  await expect(dialog.getByRole('cell', { name: '9223372036854775807' })).toBeVisible();
  await expect(dialog.getByRole('button', { name: 'Apply transfer transaction' })).toBeDisabled();
  await dialog.getByRole('checkbox', { name: /I approve transferring/ }).check();
  await dialog.getByRole('button', { name: 'Apply transfer transaction' }).click();
  const outcome = dialog.getByRole('region', { name: 'Transfer outcome' });
  await expect(outcome).toContainText('Staged 300');
  await dialog.getByRole('button', { name: 'Cancel transfer' }).click();
  await expect(dialog.getByRole('button', { name: 'Cancelling…' })).toBeDisabled();
  await settle(page, 'apply_data_transfer', { status: 'unknown', read: 500, written: 0, rejected: 0, error: { code: 'transfer_unknown', message: 'The destination did not confirm whether it committed.', retryable: false } });
  await expect(outcome).toContainText('Commit outcome unknown · Read 500 · Written —');
  await expect(outcome.getByRole('alert')).toContainText('did not confirm');
  // The same approval cannot run twice.
  await expect(dialog.getByRole('button', { name: 'Apply transfer transaction' })).toHaveCount(0);
});

test('M08 confirms the destination by name and shows why the client stopped', async ({ page }) => {
  await mountFixture(page, { extraLocal: true });
  await mockCommands(page, {
    prepare_database_backup: { id: 'backup-1', archive: 'C:\\backups\\shop.dump', destination: 'Local PostgreSQL', toolVersion: '16.11', serverVersion: '16.11', sha256: null },
    run_database_backup: { queue: [
      { reject: { code: 'backup_process', message: 'The database client reported an error.', details: 'pg_dump: error: permission denied for table orders' } },
      { version: 1, engine: 'postgres', serverVersion: '16.11', formatVersion: 1, size: 10, sha256: 'a'.repeat(64), tables: 2 },
    ] },
  });
  await openTool(page, 'Backup and restore');
  const dialog = page.getByRole('dialog', { name: 'Backup and restore' });
  await dialog.getByLabel('Connection').selectOption({ label: 'Local PostgreSQL' });
  const write = async () => {
    await dialog.getByRole('button', { name: 'Review backup operation' }).click();
    await dialog.getByLabel('Type the connection name to confirm').fill('Local');
    await expect(dialog.getByRole('button', { name: 'Write backup' })).toBeDisabled();
    await dialog.getByLabel('Type the connection name to confirm').fill('Local PostgreSQL');
    await dialog.getByRole('button', { name: 'Write backup' }).click();
  };
  await write();
  await expect(dialog.getByRole('alert')).toContainText('The database client reported an error.');
  await expect(dialog.getByLabel('Database client log')).toHaveText('pg_dump: error: permission denied for table orders');
  await write();
  await expect(dialog.getByRole('status')).toContainText('Backup completed · 2 tables');
  await expect(dialog.getByLabel('Database client log')).toHaveCount(0);
  await dialog.getByLabel('Operation').selectOption('restore');
  await expect(dialog.getByText(/Restore only a trusted backup/)).toBeVisible();
});

test('M09 shows the permission difference and opens a confirmed draft without running it', async ({ page }) => {
  await mountFixture(page);
  const me = { name: 'rowquill', host: null }, team = { name: 'team', host: null };
  await mockCommands(page, {
    list_database_roles: { current: me, principals: [me, team], memberships: [{ member: me, role: team }],
      grants: [{ principal: me, schema: 'public', table: 'orders', privilege: 'SELECT' }, { principal: me, schema: 'public', table: 'orders', privilege: 'INSERT' },
        { principal: team, schema: 'public', table: 'orders', privilege: 'DELETE' }], stamp: 'stamp-1', partial: true },
    preview_database_grant: 'REVOKE INSERT ON TABLE "public"."orders" FROM "rowquill";',
  });
  await openTool(page, 'Users and roles');
  const dialog = page.getByRole('dialog', { name: 'Users and roles' });
  await expect(dialog.getByText('Only permissions visible to this account are shown.')).toBeVisible();
  await expect(dialog.getByRole('listitem').filter({ hasText: 'DELETE' })).toContainText('team');
  await dialog.getByLabel('Operation').selectOption('revoke');
  await dialog.getByLabel('Schema').fill('public');
  await dialog.getByLabel('Table', { exact: true }).fill('orders');
  await dialog.getByRole('combobox', { name: 'Permission' }).selectOption('insert');
  // Removing the permission of the current account needs its exact name.
  await expect(dialog.getByRole('button', { name: 'Preview permission change' })).toBeDisabled();
  await dialog.getByLabel('Type the exact account or role name').fill('rowquill');
  await dialog.getByRole('button', { name: 'Preview permission change' }).click();
  await expect(dialog.getByText('Before · SELECT, INSERT → After · SELECT')).toBeVisible();
  await dialog.getByRole('button', { name: 'Open as SQL draft' }).click();
  await expect(dialog).toBeHidden();
  await expect(page.getByRole('region', { name: 'SQL editor' })).toContainText('REVOKE INSERT');
  const changes = await calls(page, 'preview_database_grant');
  expect(changes).toHaveLength(2);
  expect(changes[1]).toMatchObject({ expected: 'stamp-1', confirmation: 'rowquill', edit: { kind: 'table', privilege: 'insert', revoke: true } });
});
