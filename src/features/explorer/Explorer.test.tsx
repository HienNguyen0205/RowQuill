import { expect, it } from 'vitest';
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
