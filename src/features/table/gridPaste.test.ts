import { expect, test } from 'vitest';
import type { TableColumn, TablePage } from '../../ipc/contracts';
import { planPaste } from './gridPaste';

const columns = ['a', 'b', 'c'].map(name => ({ name, editable: true, nullable: true, inputType: 'text' }) as TableColumn);
const page = {
  table: { columns }, canUpdate: true, canInsert: true,
  rows: Array.from({ length: 201 }, (_, index) => ({ cells: ['old', null, null], identity: { originalPk: [String(index)], rowVersion: '1' } })),
} as TablePage;
const target = { page, changes: [], rows: page.rows.map((_, index) => index), columns: [0, 1, 2], engine: 'postgres' as const };

test('g02_plan_paste maps quoted TSV by displayed row and column order', () => {
  const plan = planPaste('a\t"b\nb"\tc\r\nd\te\t""\r\n', { ...target, rows: [1, 0] });
  expect(plan.changes.map(change => change.row)).toEqual([1, 0]);
  expect(plan.changes.map(change => change.operation)).toMatchObject([{ values: { a: 'a', b: 'b\nb', c: 'c' } }, { values: { a: 'd', b: 'e', c: '' } }]);
});

test('g02 rejects the entire batch on an invalid target or excessive rows', () => {
  expect(planPaste('x\ny', { ...target, rows: [0] })).toMatchObject({ issue: 'outside', changes: [] });
  expect(planPaste(Array(201).fill('x').join('\n'), target)).toMatchObject({ issue: 'limit', changes: [] });
  const binary = { ...page, rows: [{ ...page.rows[0], binary: [0] }] };
  expect(planPaste('x', { ...target, page: binary })).toMatchObject({ issue: 'locked', changes: [] });
});

test('g02 checks MySQL declared numerics and SQLite numeric affinity', () => {
  const table = { ...page.table, columns: [{ ...columns[0], dataType: 'int unsigned' }] };
  const one = { ...target, page: { ...page, table }, columns: [0] };
  expect(planPaste('abc', { ...one, engine: 'mysql' }).issue).toBe('type');
  expect(planPaste('-1', { ...one, engine: 'mysql' }).issue).toBe('type');
  expect(planPaste('4294967295', { ...one, engine: 'mysql' }).issue).toBeUndefined();
  expect(planPaste('4294967296', { ...one, engine: 'mysql' }).issue).toBe('type');
  expect(planPaste('1.2.3', { ...one, engine: 'sqlite' }).issue).toBe('type');
});
