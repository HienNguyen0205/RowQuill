import { render, renderHook } from '@testing-library/react';
import { createElement } from 'react';
import { expect, it, vi } from 'vitest';
import { useStableHandlers } from '../../app/useStableHandlers';
import { Explorer } from './Explorer';
import { useMessage } from '../../app/strings';

vi.mock('../../app/strings', async importOriginal => {
  const strings = await importOriginal<typeof import('../../app/strings')>();
  return { ...strings, useMessage: vi.fn(strings.useMessage) };
});
import type { ObjectRef } from '../../ipc/contracts';
import { qualifiedName, withCatalogPage } from './objectSearch';

const database: ObjectRef = { connectionId: 'one', database: 'test', kind: 'database', name: 'test' };
const table: ObjectRef = { ...database, kind: 'table', schema: 'Sales.QA', name: '2026"Orders' };

it('refresh_ignores_stale_response', () => {
  const current = { generation: 4, parent: database, objects: [table] };
  expect(withCatalogPage(current, { generation: 3, parent: database, objects: [] })).toBe(current);
});

it('quotes_mixed_case_and_dotted_names', () => {
  expect(qualifiedName(table)).toBe('"Sales.QA"."2026""Orders"');
});

it('stable handlers call the latest version', () => {
  const { result, rerender } = renderHook(({ name }) => useStableHandlers({ name: () => name }), { initialProps: { name: 'first' } });
  const saved = result.current;
  rerender({ name: 'second' });
  expect(result.current).toBe(saved);
  expect(saved.name()).toBe('second');
});

it('does not render again when only its parent changes', () => {
  const profiles: never[] = [];
  function Parent({ text }: { text: string }) {
    const handlers = useStableHandlers({
      onCloseSearch: () => text, onOpenSearch: () => text, onAdd: () => text,
      onEdit: () => text, onRemove: () => text, onActivate: () => text, onPreview: () => text,
    });
    return createElement(Explorer, { profiles, searchOpen: false, ...handlers });
  }
  const { rerender } = render(createElement(Parent, { text: 'SELECT' }));
  const renders = vi.mocked(useMessage).mock.calls.length;
  rerender(createElement(Parent, { text: 'SELECT 1' }));
  expect(useMessage).toHaveBeenCalledTimes(renders);
});
