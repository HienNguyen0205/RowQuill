import { expect, test } from 'vitest';
import { filterRows, matchColumn } from './columnFilters';

test('a01_match_column distinguishes NULL, empty, quotes and exact decimals', () => {
  expect(matchColumn('', { op: 'isNull' })).toBe(false);
  expect(matchColumn(null, { op: 'isNull' })).toBe(true);
  expect(matchColumn('', { op: 'isEmpty' })).toBe(true);
  expect(matchColumn({ kind: 'masked', display: '42' }, { op: 'isNull' })).toBe(false);
  expect(matchColumn('9223372036854775807', { op: 'gt', value: '9223372036854775806', type: 'number' })).toBe(true);
  expect(matchColumn("O'Reilly 100%", { op: 'contains', value: '%_' })).toBe(false);
  const cells = [['Hà Nội', '5'], ['Huế', null], ['Huế', '7'], ['Đà Nẵng', '10']];
  expect(filterRows([3, 2, 1, 0], {
    0: [{ op: 'oneOf', values: ['Hà Nội', 'Huế'] }],
    1: [{ op: 'isNull' }, { op: 'gte', value: '7', type: 'number' }],
  }, (row, col) => cells[row][col])).toEqual([2, 1]);
});
