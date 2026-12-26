import { fireEvent, render, screen, within } from '@testing-library/react';
import { expect, test, vi } from 'vitest';
import * as ipc from '../../ipc/client';
import type { TablePage } from '../../ipc/contracts';
import { TableTab } from './TableTab';

vi.mock('../../ipc/client', () => ({ browseTable: vi.fn(), applyTableEdits: vi.fn() }));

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
