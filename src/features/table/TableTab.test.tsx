import { fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, expect, test, vi } from 'vitest';
import * as ipc from '../../ipc/client';
import type { TablePage } from '../../ipc/contracts';
import { LocaleContext } from '../../app/strings';
import { TableTab } from './TableTab';

vi.mock('../../ipc/client', () => ({ desktopAvailable: true, browseTable: vi.fn(), applyTableEdits: vi.fn(), viewRules: vi.fn(async () => undefined) }));
afterEach(() => vi.restoreAllMocks());

test('blocks binary SQLite cells even in editable columns and keeps adjacent text editable', async () => {
  const object = { name: 'orders', schema: 'main', connectionId: 'local', database: 'orders.sqlite', kind: 'table' } as const;
  const columns = ['payload', 'customer'].map(name => ({ name, dataType: 'TEXT', typeOid: 0, inputType: 'text', editable: true, nullable: true, hasDefault: false }));
  vi.mocked(ipc.browseTable).mockResolvedValue({
    table: { object, endpoint: { host: '', port: 0, user: '', ssh: null }, oid: 0, primaryKey: [], columns },
    rows: [{ cells: ['0x6162', '0x6162'], binary: [0], identity: { originalPk: ['42'], rowVersion: '1' } }],
    nextCursor: null, editable: true, readOnlyReason: null, canInsert: true, canUpdate: true, canDelete: true,
  });
  render(<TableTab object={object} engine="sqlite" density="normal" onDensity={() => {}} onDirty={() => {}} />);
  const grid = await screen.findByRole('grid');
  fireEvent.keyDown(grid, { key: 'F2' });
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(screen.getByRole('alert').textContent).toBe('Binary values cannot be edited in the grid.');
  fireEvent.keyDown(grid, { key: 'ArrowRight' });
  fireEvent.keyDown(grid, { key: 'F2' });
  expect(screen.getByRole('dialog', { name: 'Edit customer' })).toBeTruthy();
  expect(screen.queryByRole('alert')).toBeNull();
});

test('F4 follows a complete composite key in constraint order and disambiguates shared columns', async () => {
  const object = { name: 'orders', schema: 'sales', connectionId: 'local', database: 'db', kind: 'table' } as const;
  const target = { ...object, schema: 'crm', name: 'customers' };
  const columns = ['customer_id', 'tenant'].map(name => ({ name, dataType: 'text', typeOid: 25, inputType: 'text', editable: false, nullable: true, hasDefault: false }));
  vi.mocked(ipc.browseTable).mockResolvedValue({
    table: { object, endpoint: { host: 'localhost', port: 5432, user: 'postgres', ssh: null }, oid: 42, primaryKey: [], columns },
    rows: [{ cells: ['007', null], identity: null }, { cells: ['007', ''], identity: null }],
    foreignKeys: [
      { name: 'customer_fk', columns: ['tenant', 'customer_id'], target, targetColumns: ['tenant_code', 'id'], rules: '' },
      { name: 'tenant_fk', columns: ['tenant'], target: { ...object, name: 'tenants' }, targetColumns: ['code'], rules: '' },
    ],
    nextCursor: null, editable: false, readOnlyReason: null, canInsert: false, canUpdate: false, canDelete: false,
  });
  const follow = vi.fn();
  render(<TableTab object={object} density="normal" onDensity={() => {}} onDirty={() => {}} onFollow={follow} locked />);
  const grid = await screen.findByRole('grid');
  fireEvent.keyDown(grid, { key: 'F4' });
  expect(follow).not.toHaveBeenCalled();
  fireEvent.keyDown(grid, { key: 'ArrowDown' });
  fireEvent.keyDown(grid, { key: 'ArrowRight' });
  fireEvent.keyDown(grid, { key: 'F4' });
  fireEvent.click(screen.getByRole('button', { name: /customer_fk/ }));
  expect(follow).toHaveBeenCalledWith(target, [{ column: 'tenant_code', value: '' }, { column: 'id', value: '007' }]);
});

test('keeps both pending row changes visible after an edit conflict', async () => {
  const object = { name: 'orders', schema: 'sales', connectionId: 'local', database: 'postgres', kind: 'table' } as const;
  const page: TablePage = {
    table: { object, endpoint: { host: 'localhost', port: 5432, user: 'postgres', ssh: null }, oid: 42, primaryKey: ['id'], columns: [{ name: 'id', dataType: 'bigint', typeOid: 20, inputType: 'int8', editable: true, nullable: false, hasDefault: false }] },
    rows: [{ cells: ['23'], identity: { originalPk: ['23'], rowVersion: '1' } }, { cells: ['24'], identity: { originalPk: ['24'], rowVersion: '2' } }],
    nextCursor: null, editable: true, readOnlyReason: null, canInsert: true, canUpdate: true, canDelete: true,
  };
  vi.mocked(ipc.browseTable).mockResolvedValue(page);
  vi.mocked(ipc.applyTableEdits).mockResolvedValue({ status: 'conflict', operationIndex: 1, error: { code: 'edit_conflict', message: 'The row changed', retryable: true } });
  render(<TableTab object={object} density="normal" onDensity={() => {}} onDirty={() => {}} />);
  const grid = await screen.findByRole('grid');
  fireEvent.keyDown(grid, { key: 'F2' });
  fireEvent.change(screen.getByRole('textbox', { name: 'Value' }), { target: { value: '9223372036854775807' } });
  fireEvent.click(screen.getByRole('button', { name: 'Stage change' }));
  fireEvent.keyDown(grid, { key: 'ArrowDown' });
  fireEvent.keyDown(grid, { key: 'Delete' });
  fireEvent.click(screen.getByRole('button', { name: 'Review 2 changes' }));
  const diff = screen.getByRole('dialog', { name: 'Review table changes' });
  fireEvent.click(within(diff).getByRole('button', { name: 'Apply transaction' }));
  expect(await within(diff).findByText(/The row changed/)).toBeTruthy();
  expect(within(diff).getByText('9223372036854775807')).toBeTruthy();
  expect(within(diff).getByText('Delete row')).toBeTruthy();
});

test.each(['reload fails', 'primary key changes', 'row moved'] as const)('marks a committed cell safely when %s', async situation => {
  vi.clearAllMocks();
  vi.spyOn(Element.prototype, 'clientWidth', 'get').mockReturnValue(800);
  vi.spyOn(Element.prototype, 'clientHeight', 'get').mockReturnValue(600);
  const object = { name: 'orders', schema: 'sales', connectionId: 'local', database: 'postgres', kind: 'table' } as const;
  const idColumn = { name: 'id', dataType: 'bigint', typeOid: 20, inputType: 'int8', editable: true, nullable: false, hasDefault: false };
  const page: TablePage = {
    table: { object, endpoint: { host: 'localhost', port: 5432, user: 'postgres', ssh: null }, oid: 42, primaryKey: ['id'],
      columns: [idColumn, { ...idColumn, name: 'customer', dataType: 'text', typeOid: 25, inputType: 'text' }] },
    rows: [{ cells: ['23', 'Old'], identity: { originalPk: ['23'], rowVersion: '1' } },
      { cells: ['24', 'Other'], identity: { originalPk: ['24'], rowVersion: '2' } }],
    nextCursor: null, editable: true, readOnlyReason: null, canInsert: true, canUpdate: true, canDelete: true,
  };
  const reload = vi.mocked(ipc.browseTable).mockResolvedValueOnce(page);
  if (situation === 'reload fails') reload.mockRejectedValueOnce(new Error('Reload failed'));
  else reload.mockResolvedValueOnce({ ...page, rows: [
    page.rows[1], { cells: ['23', situation === 'row moved' ? 'New' : 'Different row with old key'], identity: { originalPk: ['23'], rowVersion: '3' } },
  ] });
  vi.mocked(ipc.applyTableEdits).mockResolvedValue({ status: 'committed', operationIndex: null, error: null });
  const { container } = render(<TableTab object={object} density="normal" onDensity={() => {}} onDirty={() => {}} />);
  const grid = await screen.findByRole('grid');
  if (situation !== 'primary key changes') fireEvent.keyDown(grid, { key: 'ArrowRight' });
  fireEvent.keyDown(grid, { key: 'F2' });
  fireEvent.change(screen.getByRole('textbox', { name: 'Value' }), { target: { value: situation === 'primary key changes' ? '25' : 'New' } });
  fireEvent.click(screen.getByRole('button', { name: 'Stage change' }));
  fireEvent.click(screen.getByRole('button', { name: 'Review 1 change' }));
  fireEvent.click(screen.getByRole('button', { name: 'Apply transaction' }));
  expect(await screen.findByText('Saved 1 change')).toBeTruthy();

  if (situation === 'row moved') {
    const cell = await screen.findByRole('gridcell', { name: 'New' });
    expect(cell.getAttribute('data-edit')).toBe('saved');
    expect(cell.closest('[role="row"]')?.getAttribute('aria-rowindex')).toBe('3');
    expect(container.querySelectorAll('[data-edit="saved"]')).toHaveLength(1);
  } else {
    if (situation === 'reload fails') expect((await screen.findByRole('alert')).textContent).toContain('Reload failed');
    else await screen.findByRole('gridcell', { name: 'Different row with old key' });
    expect(container.querySelector('[data-edit="saved"]')).toBeNull();
  }
});

test.each([
  { stored: 'one\r\ntwo', eol: '\r\n' },
  { stored: 'one\ntwo', eol: '\n' },
  { stored: 'one\r\ntwo\nold', eol: '\r\n' },
])('keeps line endings when editing $stored', async ({ stored, eol }) => {
  vi.clearAllMocks();
  const object = { name: 'orders', schema: 'sales', connectionId: 'local', database: 'postgres', kind: 'table' } as const;
  const page: TablePage = {
    table: { object, endpoint: { host: 'localhost', port: 5432, user: 'postgres', ssh: null }, oid: 42, primaryKey: ['id'], columns: [
      { name: 'id', dataType: 'bigint', typeOid: 20, inputType: 'int8', editable: true, nullable: false, hasDefault: false },
      { name: 'note', dataType: 'text', typeOid: 25, inputType: 'text', editable: true, nullable: false, hasDefault: false },
    ] },
    rows: [{ cells: ['23', stored], identity: { originalPk: ['23'], rowVersion: '1' } }],
    nextCursor: null, editable: true, readOnlyReason: null, canInsert: true, canUpdate: true, canDelete: true,
  };
  vi.mocked(ipc.browseTable).mockResolvedValue(page);
  vi.mocked(ipc.applyTableEdits).mockResolvedValue({ status: 'committed', operationIndex: null, error: null });
  render(<TableTab object={object} density="normal" onDensity={() => {}} onDirty={() => {}} />);
  const grid = await screen.findByRole('grid');
  fireEvent.keyDown(grid, { key: 'ArrowRight' });
  fireEvent.keyDown(grid, { key: 'F2' });
  fireEvent.click(screen.getByRole('button', { name: 'Stage change' }));
  expect(screen.queryByRole('button', { name: 'Review 1 change' })).toBeNull();
  fireEvent.keyDown(grid, { key: 'F2' });
  fireEvent.change(screen.getByRole('textbox', { name: 'Value' }), { target: { value: 'one\ntwo\nthree' } });
  fireEvent.click(screen.getByRole('button', { name: 'Stage change' }));
  fireEvent.click(screen.getByRole('button', { name: 'Review 1 change' }));
  fireEvent.click(screen.getByRole('button', { name: 'Apply transaction' }));
  expect(ipc.applyTableEdits).toHaveBeenCalledWith(expect.objectContaining({
    operations: [expect.objectContaining({ values: { note: ['one', 'two', 'three'].join(eol) } })],
  }));
  expect(await screen.findByText('Saved 1 change')).toBeTruthy();
});

test('shows the table page and its dialogs in Vietnamese', async () => {
  const object = { name: 'orders', schema: 'main', connectionId: 'local', database: 'orders.sqlite', kind: 'table' } as const;
  const columns = [{ name: 'paid', dataType: 'BOOLEAN', typeOid: 0, inputType: 'bool', editable: true, nullable: true, hasDefault: true }];
  vi.mocked(ipc.browseTable).mockResolvedValue({
    table: { object, endpoint: { host: '', port: 0, user: '', ssh: null }, oid: 0, primaryKey: [], columns },
    rows: [{ cells: ['true'], identity: { originalPk: ['1'], rowVersion: '1' } }],
    nextCursor: null, editable: true, readOnlyReason: null, canInsert: true, canUpdate: true, canDelete: true,
  });
  render(<LocaleContext.Provider value="vi-VN"><TableTab object={object} engine="sqlite" density="normal" onDensity={() => {}} onDirty={() => {}} /></LocaleContext.Provider>);
  const grid = await screen.findByRole('grid');
  expect(screen.getByText('Trang 1')).toBeTruthy();
  for (const name of ['Trang trước', 'Trang sau', 'Cột hiển thị']) expect(screen.getByRole('button', { name })).toBeTruthy();
  expect(screen.getByPlaceholderText('Bằng')).toBeTruthy();
  fireEvent.keyDown(grid, { key: 'F2' });
  const edit = screen.getByRole('dialog', { name: 'Sửa paid' });
  for (const text of ['Chọn giá trị', 'Đúng', 'Sai', 'Đặt NULL']) expect(within(edit).getByText(text)).toBeTruthy();
  fireEvent.click(within(edit).getByRole('button', { name: 'Hủy' }));
  fireEvent.click(screen.getByRole('button', { name: 'Thêm hàng' }));
  const insert = screen.getByRole('dialog', { name: 'Thêm hàng' });
  for (const name of ['Mặc định', 'Giá trị']) expect(within(insert).getByRole('option', { name })).toBeTruthy();
  fireEvent.click(within(insert).getByRole('button', { name: 'Ghi nhận hàng thêm' }));
  expect(screen.getByText(/Xem lại hoặc bỏ các thay đổi trước khi chuyển trang/)).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: 'Xem 1 thay đổi' }));
  const review = screen.getByRole('dialog', { name: 'Xem lại thay đổi dữ liệu' });
  for (const text of ['Dùng giá trị mặc định của cột', /Các thay đổi được áp dụng trong một giao dịch/]) expect(within(review).getByText(text)).toBeTruthy();
});
