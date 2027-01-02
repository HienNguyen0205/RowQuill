import type { Row } from '../../ipc/contracts';

export type Density = 'compact' | 'normal' | 'comfortable';
export const rowHeights: Record<Density, number> = { compact: 24, normal: 28, comfortable: 34 };
export interface SortOrder { column: number; ascending: boolean }
export interface GridPoint { row: number; column: number }
export interface GridSelection { anchor: GridPoint; active: GridPoint }
export type Scalar = string | null | { kind: 'binary' } | { kind: 'masked'; display?: string };
export interface VisibleSlice {
  rowIds: readonly number[];
  columnIds: readonly number[];
  columns: readonly { id: number; label: string; typeHint?: string }[];
  cell: (rowId: number, columnId: number) => Scalar;
  scope: 'page' | 'loaded';
  truncated: boolean;
}
const natural = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });
export const numberText = /^-?\d+(?:\.\d+)?(?:e[+-]?\d+)?$/i;

function decimal(value: string) {
  const negative = value.startsWith('-');
  const [mantissa, exponent = '0'] = (negative ? value.slice(1) : value).toLowerCase().split('e');
  const [integer, fraction = ''] = mantissa.split('.');
  const untrimmed = integer + fraction;
  const digits = untrimmed.replace(/^0+/, '');
  if (!digits) return { sign: 0, point: 0n, digits: '' };
  let end = digits.length;
  while (digits[end - 1] === '0') end--;
  return { sign: negative ? -1 : 1, point: BigInt(exponent) + BigInt(digits.length - fraction.length),
    digits: digits.slice(0, end) };
}

function compareNumbers(a: string, b: string) {
  const left = Number(a), right = Number(b);
  if (left < right) return -1;
  if (left > right) return 1;
  if (a === b) return 0;
  const x = decimal(a), y = decimal(b);
  if (x.sign !== y.sign) return x.sign - y.sign;
  if (!x.sign) return 0;
  const magnitude = x.point < y.point ? -1 : x.point > y.point ? 1
    : x.digits < y.digits ? -1 : x.digits > y.digits ? 1 : 0;
  return x.sign * magnitude;
}

export function orderedRows(rows: Row[], filter: string, sort: SortOrder | undefined, columns: number[], masked?: (row: number, column: number) => boolean) {
  const needle = filter.trim().toLowerCase();
  const visible = rows.flatMap((row, index) => !needle || columns.some(column => !masked?.(index, column) && (row[column] ?? 'NULL').toLowerCase().includes(needle)) ? [index] : []);
  if (!sort) return visible;
  const numeric = rows.every(row => row[sort.column] == null || numberText.test(row[sort.column]!));
  return visible.sort((left, right) => {
    const a = masked?.(left, sort.column) ? null : rows[left][sort.column];
    const b = masked?.(right, sort.column) ? null : rows[right][sort.column];
    const order = a == null ? (b == null ? 0 : 1) : b == null ? -1 : numeric ? compareNumbers(a, b) : natural.compare(a, b);
    return (sort.ascending ? order : -order) || left - right;
  });
}

export function bounds(selection: GridSelection) {
  return { top: Math.min(selection.anchor.row, selection.active.row), bottom: Math.max(selection.anchor.row, selection.active.row),
    left: Math.min(selection.anchor.column, selection.active.column), right: Math.max(selection.anchor.column, selection.active.column) };
}

function tsvValue(text: string) { return !text || /[\t\r\n"]/.test(text) ? `"${text.replaceAll('"', '""')}"` : text; }

export function toTsv(rows: Row[], headers: string[], rowIds: number[], columnIds: number[], withHeaders = false) {
  const lines = rowIds.map(id => columnIds.map(column => tsvValue(rows[id]?.[column] ?? 'NULL')).join('\t'));
  if (withHeaders) lines.unshift(columnIds.map(column => tsvValue(headers[column])).join('\t'));
  return lines.join('\n');
}
