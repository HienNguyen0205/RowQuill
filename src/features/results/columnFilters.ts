import type { ColumnRule, Row } from '../../ipc/contracts';
import { alignDecimal, decimalFromText } from './decimal';
import { orderedRows, type Scalar, type SortOrder, type VisibleSlice } from './gridModel';

export const columnValueLimit = 100;
export const columnGroupLimit = 16;
export const columnRuleLimit = 8;
export type ColumnRuleMap = Readonly<Record<number, readonly ColumnRule[]>>;
export interface QueryGridView { filter: string; sort?: SortOrder; hidden: number[]; columnRules: ColumnRuleMap }

function compareText(left: string, right: string) {
  const other = right[Symbol.iterator]();
  for (const point of left) {
    const next = other.next();
    if (next.done) return 1;
    if (point !== next.value) return point.codePointAt(0)! - next.value.codePointAt(0)!;
  }
  return other.next().done ? 0 : -1;
}

export function compareColumnValues(left: string, right: string, type: 'number' | 'text'): number | undefined {
  if (type === 'text') return compareText(left, right);
  const a = decimalFromText(left);
  const b = decimalFromText(right);
  if (!a || !b) return undefined;
  const aligned = alignDecimal(a, b);
  return aligned.left < aligned.right ? -1 : aligned.left > aligned.right ? 1 : 0;
}

export function matchColumn(value: Scalar, rule: ColumnRule): boolean {
  if (rule.op === 'isNull') return value === null;
  if (typeof value !== 'string') return false;
  switch (rule.op) {
    case 'isEmpty': return value === '';
    case 'oneOf': return rule.values.includes(value);
    case 'eq': return value === rule.value;
    case 'ne': return value !== rule.value;
    case 'contains': return value.includes(rule.value);
    case 'startsWith': return value.startsWith(rule.value);
    case 'between': {
      const low = compareColumnValues(value, rule.lower, rule.type);
      const high = compareColumnValues(value, rule.upper, rule.type);
      return low !== undefined && high !== undefined && low >= 0 && high <= 0;
    }
    default: {
      const compared = compareColumnValues(value, rule.value, rule.type);
      if (compared === undefined) return false;
      switch (rule.op) {
        case 'lt': return compared < 0;
        case 'lte': return compared <= 0;
        case 'gt': return compared > 0;
        case 'gte': return compared >= 0;
      }
    }
  }
}

export function filterRows<T extends readonly number[]>(rows: T, rules: ColumnRuleMap, cell: VisibleSlice['cell']): T | number[] {
  const groups = Object.entries(rules).filter(([, group]) => group.length).map(([id, group]) => [Number(id), group] as const);
  if (!groups.length) return rows;
  return rows.filter(row => groups.every(([column, group]) => {
    const value = cell(row, column);
    return group.some(rule => matchColumn(value, rule));
  }));
}

export function queryRowIds(rows: Row[], filter: string, sort: SortOrder | undefined, visibleColumns: number[],
  maskedColumns: ReadonlySet<number>, cell: VisibleSlice['cell'], rules: ColumnRuleMap): number[] {
  const ordinals = orderedRows(rows, filter, sort && !maskedColumns.has(sort.column) ? sort : undefined, visibleColumns,
    (row, column) => (cell(row, column) as { kind?: string } | null)?.kind === 'masked');
  return filterRows(ordinals, rules, cell);
}

export function numericColumn(dataType?: string) {
  return dataType === undefined || /^(?:tinyint|smallint|mediumint|int|integer|bigint|serial|bigserial|smallserial|u?int[248]|numeric|decimal|double|float|float[48]|real|number)(?=$|[ (])/i.test(dataType);
}
