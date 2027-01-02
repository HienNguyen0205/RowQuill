import { alignDecimal, averageDecimalValue, compareDecimal, decimalFromText, decimalString, type Decimal } from './decimal';
import type { Scalar, VisibleSlice } from './gridModel';

export const aggregates = ['count', 'sum', 'avg', 'min', 'max'] as const;
export type Aggregate = typeof aggregates[number];
export type Dimension = string | null;
export type Drilldown = (filters: readonly { column: number; value: Scalar }[]) => void;

export function isAggregate(value: unknown): value is Aggregate {
  return aggregates.some(aggregate => aggregate === value);
}

export function isColumnId(value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0;
}

export function isDimension(value: Scalar): value is Dimension {
  return value === null || typeof value === 'string';
}

export interface Accumulator {
  count: number;
  numericCount: number;
  sum: Decimal;
  min?: Decimal;
  max?: Decimal;
}

export function accumulator(): Accumulator {
  return { count: 0, numericCount: 0, sum: { units: 0n, scale: 0 } };
}

export function collect(target: Accumulator, value: Scalar, aggregate: Aggregate, parsed?: Decimal) {
  if (value === null || typeof value === 'object' && value.kind === 'masked') return;
  target.count++;
  if (aggregate === 'count' || typeof value !== 'string') return;
  const number = parsed ?? decimalFromText(value);
  if (!number) return;
  target.numericCount++;
  if (aggregate === 'sum' || aggregate === 'avg') {
    const aligned = alignDecimal(target.sum, number);
    target.sum = { units: aligned.left + aligned.right, scale: aligned.scale };
  }
  if (aggregate === 'min' && (!target.min || compareDecimal(number, target.min) < 0)) target.min = number;
  if (aggregate === 'max' && (!target.max || compareDecimal(number, target.max) > 0)) target.max = number;
}

export function merge(target: Accumulator, source: Accumulator, aggregate: Aggregate) {
  target.count += source.count;
  target.numericCount += source.numericCount;
  if (aggregate === 'sum' || aggregate === 'avg') {
    const aligned = alignDecimal(target.sum, source.sum);
    target.sum = { units: aligned.left + aligned.right, scale: aligned.scale };
  }
  if (source.min && (!target.min || compareDecimal(source.min, target.min) < 0)) target.min = source.min;
  if (source.max && (!target.max || compareDecimal(source.max, target.max) > 0)) target.max = source.max;
}

export function aggregateValue(value: Accumulator, kind: Aggregate): string | null {
  const decimal = aggregateDecimal(value, kind);
  return decimal ? decimalString(decimal) : null;
}

export function aggregateDecimal(value: Accumulator, kind: Aggregate): Decimal | undefined {
  if (kind === 'count') return { units: BigInt(value.count), scale: 0 };
  if (!value.numericCount) return undefined;
  if (kind === 'avg') return averageDecimalValue(value.sum, value.numericCount);
  return value[kind];
}

export interface AnalysisSnapshot {
  columns: VisibleSlice['columns'];
  values: Scalar[][];
  scope: VisibleSlice['scope'];
  truncated: boolean;
}

export function analysisSnapshot(slice: VisibleSlice, ids: readonly number[]): AnalysisSnapshot {
  const requested = new Set(ids);
  const columns = slice.columns.filter(({ id }) => requested.has(id) && slice.columnIds.includes(id));
  const values = slice.rowIds.map(row => columns.map(({ id }): Scalar => {
    const value = slice.cell(row, id);
    return typeof value === 'object' && value?.kind === 'masked' ? { kind: 'masked' } : value;
  }));
  return { columns, values, scope: slice.scope, truncated: slice.truncated };
}

export function snapshotSlice(snapshot: AnalysisSnapshot): VisibleSlice {
  const indexes = new Map(snapshot.columns.map(({ id }, index) => [id, index]));
  return {
    rowIds: snapshot.values.map((_, index) => index),
    columnIds: snapshot.columns.map(({ id }) => id),
    columns: snapshot.columns,
    cell: (row, column) => snapshot.values[row][indexes.get(column)!] ?? null,
    scope: snapshot.scope,
    truncated: snapshot.truncated,
  };
}
