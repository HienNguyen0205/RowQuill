import { expect, it, vi } from 'vitest';
import type { WorkspaceDraft, WorkspaceSnapshot } from '../ipc/contracts';
import { defaultLayout, draftOf, holdsWork, sameWorkspace, workspaceWriter } from './workspaceModel';

it('restores_unsaved_tabs_and_layout_without_restoring_session', async () => {
  const input = { id: 'first', title: 'notes.sql', text: 'select 2', savedText: 'select 1', connectionId: 'pg', eol: '\n', path: 'D:/notes.sql', selection: { anchorUtf16: 2, focusUtf16: 4 }, sessionId: 'gone' } as WorkspaceDraft & { sessionId: string };
  const pinned = { ...input, pinned: { columns: ['id'], rows: [['1']], pinnedAt: 123, truncated: false } };
  expect(draftOf(pinned)).not.toHaveProperty('pinned');
  const snapshot = { activeId: input.id, tabs: [draftOf(input)], layout: { ...defaultLayout, explorerWidth: 300 } };
  const copy = JSON.parse(JSON.stringify(snapshot)) as WorkspaceSnapshot;
  expect(copy.tabs[0]).not.toHaveProperty('sessionId');
  expect(copy.tabs[0].text).not.toBe(copy.tabs[0].savedText);
  expect(sameWorkspace(snapshot, copy)).toBe(true);
  const calls: string[] = [];
  const writer = workspaceWriter(vi.fn(async state => { calls.push(state.tabs[0].text); }));
  await Promise.all([writer(snapshot), writer({ ...snapshot, tabs: [{ ...snapshot.tabs[0], text: 'select 3' }] })]);
  expect(calls).toEqual(['select 2', 'select 3']);
});

it('keeps the foreign key filter of a table tab', () => {
  const tab = { id: 'c', title: 'customers', text: '', savedText: '', connectionId: 'pg', eol: '\n', selection: { anchorUtf16: 0, focusUtf16: 0 }, referenceFilters: [{ column: 'id', value: '7' }] } as WorkspaceDraft;
  const snapshot = { activeId: 'c', tabs: [draftOf(tab)], layout: defaultLayout };
  expect(snapshot.tabs[0]).toHaveProperty('referenceFilters', [{ column: 'id', value: '7' }]);
  expect(sameWorkspace(snapshot, { ...snapshot, tabs: [draftOf({ ...tab })] })).toBe(true);
  expect(sameWorkspace(snapshot, { ...snapshot, tabs: [draftOf({ ...tab, referenceFilters: undefined })] })).toBe(false);
});

it('a console holds work while a query runs or a transaction may be open', () => {
  expect(holdsWork(undefined, false, true)).toBe(true);
  expect(holdsWork('idle', true, false)).toBe(false);
  expect(holdsWork('inTransaction', false, false)).toBe(false);
  for (const status of ['inTransaction', 'failedTransaction', 'unknown'] as const) expect(holdsWork(status, true, false)).toBe(true);
});
