import { describe, expect, it } from 'vitest';
import { analysisFixture } from './analysisFixture';
import { pivot, type PivotSpec } from './pivot';

describe('a04_pivot', () => {
  it('merges original counts and sums for row, column, and grand totals', () => {
    const slice = analysisFixture([
      ['A', 'Left', '2'], ['B', 'Left', '4'], ['B', 'Right', '6'], ['B', 'Right', '8'], ['B', 'Right', null],
    ], ['region', 'area', 'revenue']);
    const measures = (['count', 'avg', 'sum', 'min', 'max'] as const).map(aggregate => ({ column: 2, aggregate }));
    const result = pivot(slice, { rows: [0], columns: [1], measures });
    expect(result).toMatchObject({ rows: [['A'], ['B']], columns: [['Left'], ['Right']],
      grandTotal: ['4', '5', '20', '2', '8'], grandAverage: '5',
      rowTotals: [['1', '2', '2', '2', '2'], ['3', '6', '18', '4', '8']],
      columnTotals: [['2', '3', '6', '2', '4'], ['2', '7', '14', '6', '8']],
    });
  });

  it('distinguishes SQL NULL, text, and tuples containing separators', () => {
    const slice = analysisFixture([
      [null, 'a|b', '1'], ['NULL', 'a|b', '2'], ['a|b', 'c', '3'], ['a', 'b|c', '4'],
      [{ kind: 'masked', display: 'leak' }, 'c', '5'],
    ], ['name', 'area', 'count']);
    expect(pivot(slice, { rows: [0, 1], columns: [], measures: [{ column: 2, aggregate: 'sum' }] })).toMatchObject({
      rows: [[null, 'a|b'], ['NULL', 'a|b'], ['a|b', 'c'], ['a', 'b|c']],
      rowTotals: [['1'], ['2'], ['3'], ['4']], grandTotal: ['10'],
    });
  });

  it('stops at 50,001 cells before reading any measure and handles empty sources', () => {
    const measures = [{ column: 2, aggregate: 'count' }] as PivotSpec['measures'];
    const spec = { rows: [0], columns: [1], measures };
    const exact = analysisFixture(Array.from({ length: 250 }, (_, i) => [String(i), String(i % 200), '1']), ['row', 'col', 'value']);
    expect(pivot(exact, spec)).toMatchObject({ grandTotal: ['250'] });
    const big = analysisFixture(Array.from({ length: 16_667 }, (_, i) => [String(i), String(i % 3), '1']), ['row', 'col', 'value']);
    expect(pivot({ ...big, cell: (row, column) => {
      if (column === 2) throw new Error('Measure was read before the size check');
      return big.cell(row, column);
    } }, spec)).toEqual({ issue: 'cell_limit' });
    expect(pivot({ ...exact, rowIds: [] }, spec)).toEqual({ issue: 'empty' });
  });
});
