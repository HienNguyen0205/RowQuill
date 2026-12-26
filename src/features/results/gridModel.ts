import type { Row } from '../../ipc/contracts';

export type Density = 'compact' | 'normal' | 'comfortable';
export const rowHeights: Record<Density, number> = { compact: 24, normal: 28, comfortable: 34 };
export interface SortOrder { column: number; ascending: boolean }
export interface GridPoint { row: number; column: number }
export interface GridSelection { anchor: GridPoint; active: GridPoint }
const natural = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });

export function orderedRows(rows: Row[], filter: string, sort: SortOrder | undefined, columns: number[]) {
  const needle = filter.trim().toLowerCase();
  const visible = rows.flatMap((row, index) => !needle || columns.some(column => (row[column] ?? 'NULL').toLowerCase().includes(needle)) ? [index] : []);
  if (!sort) return visible;
  return visible.sort((left, right) => {
    const a = rows[left][sort.column]; const b = rows[right][sort.column];
    const order = a == null ? (b == null ? 0 : 1) : b == null ? -1 : natural.compare(a, b);
    return (sort.ascending ? order : -order) || left - right;
  });
}

export function bounds(selection: GridSelection) {
  return { top: Math.min(selection.anchor.row, selection.active.row), bottom: Math.max(selection.anchor.row, selection.active.row),
    left: Math.min(selection.anchor.column, selection.active.column), right: Math.max(selection.anchor.column, selection.active.column) };
}

function tsvValue(text: string) { return /[\t\r\n"]/.test(text) ? `"${text.replaceAll('"', '""')}"` : text; }

export function toTsv(rows: Row[], headers: string[], rowIds: number[], columnIds: number[], withHeaders = false) {
  const lines = rowIds.map(id => columnIds.map(column => tsvValue(rows[id]?.[column] ?? 'NULL')).join('\t'));
  if (withHeaders) lines.unshift(columnIds.map(column => tsvValue(headers[column])).join('\t'));
  return lines.join('\n');
}
