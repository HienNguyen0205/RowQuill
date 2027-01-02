import { accumulator, aggregateValue, collect, isAggregate, isColumnId, isDimension, merge, type Accumulator, type Aggregate, type Dimension } from './analysisData';
import type { VisibleSlice } from './gridModel';

export const pivotLimits = { rows: 3, columns: 2, measures: 5, cells: 50_000 } as const;

export interface PivotSpec {
  rows: number[];
  columns: number[];
  measures: { column: number; aggregate: Aggregate }[];
}

export interface PivotData {
  rows: Dimension[][];
  columns: Dimension[][];
  cells: Map<number, (string | null)[]>;
  rowTotals: (string | null)[][];
  columnTotals: (string | null)[][];
  grandTotal: (string | null)[];
  grandAverage?: string;
}

export type PivotResult = PivotData | { issue: 'missing_column' | 'missing_measure' | 'invalid_spec' | 'cell_limit' | 'empty' };

function isDimensionList(value: unknown, limit: number): value is number[] {
  return Array.isArray(value) && value.length <= limit && [...value].every(isColumnId) && new Set(value).size === value.length;
}

export function isPivotSpec(value: unknown): value is PivotSpec {
  if (!value || typeof value !== 'object') return false;
  const spec = value as Partial<PivotSpec>;
  return isDimensionList(spec.rows, pivotLimits.rows) && isDimensionList(spec.columns, pivotLimits.columns)
    && Array.isArray(spec.measures) && spec.measures.length <= pivotLimits.measures
    && [...spec.measures].every(measure => !!measure && typeof measure === 'object' && isColumnId(measure.column) && isAggregate(measure.aggregate));
}

export function defaultPivotSpec(slice: VisibleSlice): PivotSpec {
  const [first, second] = slice.columnIds;
  return { rows: second === undefined ? [] : [first], columns: [], measures: first === undefined ? [] : [{ column: second ?? first, aggregate: 'count' }] };
}

export function pivotColumns(spec: PivotSpec) {
  return [...spec.rows, ...spec.columns, ...spec.measures.map(measure => measure.column)];
}

function dimensionTuple(slice: VisibleSlice, row: number, columns: readonly number[]): Dimension[] | undefined {
  const values = columns.map(column => slice.cell(row, column));
  return values.every(isDimension) ? values : undefined;
}

export function pivot(slice: VisibleSlice, spec: PivotSpec): PivotResult {
  if (!isPivotSpec(spec)) return { issue: 'invalid_spec' };
  if (!spec.measures.length) return { issue: 'missing_measure' };
  if (pivotColumns(spec).some(column => !slice.columnIds.includes(column))) return { issue: 'missing_column' };

  const rowIds = new Map<string, number>();
  const columnIds = new Map<string, number>();
  const rows: Dimension[][] = [];
  const columns: Dimension[][] = [];
  for (const rowId of slice.rowIds) {
    const row = dimensionTuple(slice, rowId, spec.rows);
    const column = dimensionTuple(slice, rowId, spec.columns);
    if (!row || !column) continue;
    const rowKey = JSON.stringify(row), columnKey = JSON.stringify(column);
    if (!rowIds.has(rowKey)) {
      rowIds.set(rowKey, rows.length);
      rows.push(row);
    }
    if (!columnIds.has(columnKey)) {
      columnIds.set(columnKey, columns.length);
      columns.push(column);
    }
    if (rows.length * columns.length * spec.measures.length > pivotLimits.cells) return { issue: 'cell_limit' };
  }
  if (!rows.length) return { issue: 'empty' };

  const start = () => spec.measures.map(accumulator);
  const values = new Map<number, Accumulator[]>();
  for (const rowId of slice.rowIds) {
    const row = dimensionTuple(slice, rowId, spec.rows);
    const column = dimensionTuple(slice, rowId, spec.columns);
    if (!row || !column) continue;
    const index = rowIds.get(JSON.stringify(row))! * columns.length + columnIds.get(JSON.stringify(column))!;
    let result = values.get(index);
    if (!result) {
      result = start();
      values.set(index, result);
    }
    spec.measures.forEach(({ column, aggregate }, measure) => collect(result[measure], slice.cell(rowId, column), aggregate));
  }

  const rowTotals = rows.map(start), columnTotals = columns.map(start), grandTotal = start();
  const finish = (state: Accumulator[]) => spec.measures.map(({ aggregate }, index) => aggregateValue(state[index], aggregate));
  const cells = new Map<number, (string | null)[]>();
  for (const [index, result] of values) {
    const row = rowTotals[Math.floor(index / columns.length)], column = columnTotals[index % columns.length];
    spec.measures.forEach(({ aggregate }, measure) => {
      merge(row[measure], result[measure], aggregate);
      merge(column[measure], result[measure], aggregate);
      merge(grandTotal[measure], result[measure], aggregate);
    });
    cells.set(index, finish(result));
  }
  const total = finish(grandTotal);
  return { rows, columns, cells, rowTotals: rowTotals.map(finish), columnTotals: columnTotals.map(finish),
    grandTotal: total, grandAverage: total[spec.measures.findIndex(measure => measure.aggregate === 'avg')] ?? undefined };
}
