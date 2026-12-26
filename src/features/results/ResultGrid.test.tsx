import { expect, it } from 'vitest';
import { orderedRows, toTsv } from './gridModel';

it('filters and sorts by stable row IDs without rounding large integers', () => {
  const rows = [['9223372036854775806', 'live'], ['9223372036854775807', 'LIVE'], [null, 'hidden']];
  expect(orderedRows(rows, 'live', { column: 0, ascending: false }, [0, 1])).toEqual([1, 0]);
  expect(toTsv(rows, ['value', 'value'], [1, 0], [0], true)).toBe('value\n9223372036854775807\n9223372036854775806');
});
