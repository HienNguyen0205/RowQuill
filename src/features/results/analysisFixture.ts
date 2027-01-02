import type { Scalar, VisibleSlice } from './gridModel';

export function analysisFixture(values: Scalar[][], labels: string[]): VisibleSlice {
  const columns = labels.map((label, id) => ({ id, label }));
  return {
    columns, columnIds: columns.map(({ id }) => id), rowIds: values.map((_, index) => index),
    cell: (row, column) => values[row][column] ?? null, scope: 'loaded', truncated: false,
  };
}
