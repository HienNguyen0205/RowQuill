import { expect, it } from 'vitest';
import type { PlanNode } from '../../ipc/contracts';
import { comparePlans, planTotals } from './comparePlans';

const node = (nodeType: string, children: PlanNode[] = [], extra: Partial<PlanNode> = {}): PlanNode =>
  ({ nodeType, children, ...extra });

it('retains a scan at its new depth when a parent is inserted and cost changes', () => {
  const before = node('Seq Scan', [], { relationName: 'a', totalCost: 8 });
  const after = node('Seq Scan', [], { relationName: 'a', totalCost: 9 });
  const rows = comparePlans(node('Limit', [before]), node('Limit', [node('Sort', [after])]));
  expect(rows).toMatchObject([
    { kind: 'same', depth: 0, after: { nodeType: 'Limit' } },
    { kind: 'added', depth: 1, after: { nodeType: 'Sort' } },
    { kind: 'same', depth: 2, before, after },
  ]);
});

it('lists removals before additions when the index and relation change', () => {
  const scan = (indexName: string, relationName: string) => node('Index Scan', [], { relationName, indexName });
  const before = node('Join', [scan('x', 'a'), scan('z', 'b')]);
  const after = node('Join', [scan('y', 'a'), scan('z', 'c')]);
  expect(comparePlans(before, after)!.map(row => row.kind)).toEqual(['same', 'removed', 'removed', 'added', 'added']);
});

it('keeps the longest ordered sequence even when sibling operations move', () => {
  const before = node('Root', [node('A'), node('B'), node('C')]);
  const after = node('Root', [node('B'), node('C'), node('A')]);
  expect(comparePlans(before, after)!.map(row => row.kind)).toEqual(['same', 'removed', 'same', 'same', 'added']);
});

it('uses actual rows and execution time before falling back to root metrics', () => {
  const root = node('Scan', [], { totalCost: 5, planRows: 3, actualRows: 4, actualTotalTime: 2 });
  expect(planTotals({ root, executionTime: 9 })).toEqual({ cost: 5, rows: 4, milliseconds: 9 });
  expect(planTotals({ root })).toEqual({ cost: 5, rows: 4, milliseconds: 2 });
  expect(planTotals({ root: node('Scan', [], { planRows: 0, actualRows: null }) })).toEqual({ rows: 0 });
  expect(planTotals({ root: node('SCAN t') })).toStrictEqual({});
});

it('compares up to 1,000 nodes per plan and skips larger trees on either side', () => {
  const root = node('Root', Array.from({ length: 999 }, () => node('Scan')));
  expect(comparePlans(root, root)).toHaveLength(1000);
  const large = node('Limit', [root]);
  expect(comparePlans(root, large)).toBeUndefined();
  expect(comparePlans(large, root)).toBeUndefined();
});
