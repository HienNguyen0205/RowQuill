import type { BinaryCell, DataChange, DataDiff, Row } from '../../ipc/contracts';

export interface ResultSnapshot {
  columns: string[];
  rows: Row[];
  binary?: BinaryCell[];
  masked?: BinaryCell[];
  truncated: boolean;
  shortenedBinary?: boolean;
  source?: string;
  pinnedAt: number;
}

export interface ResultComparison { diff: DataDiff; onlyBefore: string[]; onlyAfter: string[] }

export function sharedColumns(before: string[], after: string[]) {
  const positions = new Map<string, number[]>();
  for (let i = after.length - 1; i >= 0; i--) {
    const name = after[i];
    if (!positions.has(name)) positions.set(name, []);
    positions.get(name)!.push(i);
  }
  return before.flatMap((name, i) => {
    const j = positions.get(name)?.pop();
    return j === undefined ? [] : [{ name, before: i, after: j }];
  });
}

export function comparableColumns(before: ResultSnapshot, after: ResultSnapshot) {
  const left = new Set(before.masked?.map(([, column]) => column));
  const right = new Set(after.masked?.map(([, column]) => column));
  return sharedColumns(before.columns, after.columns).filter(column => !left.has(column.before) && !right.has(column.after));
}

function unique(rows: Row[], column: number) {
  const seen = new Set<string>();
  for (const row of rows) {
    const value = row[column];
    if (value === null || seen.has(value)) return false;
    seen.add(value);
  }
  return true;
}

/** Keys are indices in the shared column list. */
export function suggestedKey(before: ResultSnapshot, after: ResultSnapshot): number[] {
  const index = comparableColumns(before, after)
    .findIndex(column => unique(before.rows, column.before) && unique(after.rows, column.after));
  return index === -1 ? [] : [index];
}

function indexRows(rows: Row[], columns: number[], key: number[]) {
  const index = new Map<string, { row: Row; count: number }>();
  for (const source of rows) {
    const row = columns.map(i => source[i]);
    const id = JSON.stringify(key.length ? key.map(i => row[i]) : row);
    const entry = index.get(id);
    if (!entry) index.set(id, { row, count: 1 });
    else if (key.length) return undefined;
    else entry.count++;
  }
  return index;
}

export function compareResults(before: ResultSnapshot, after: ResultSnapshot, key: number[]): ResultComparison | 'duplicateKey' | 'noSharedColumns' {
  const allShared = sharedColumns(before.columns, after.columns);
  const shared = comparableColumns(before, after);
  if (!shared.length) return 'noSharedColumns';
  const left = shared.map(column => column.before);
  const right = shared.map(column => column.after);
  const selectedKey = key.every(index => index >= 0 && index < shared.length) ? key : [];
  const previous = indexRows(before.rows, left, selectedKey);
  const current = indexRows(after.rows, right, selectedKey);
  if (!previous || !current) return 'duplicateKey';

  const columns = shared.map(column => column.name);
  const heading = selectedKey.length ? selectedKey : [0];
  const diff: DataDiff = { columns, primaryKey: heading.map(i => columns[i]), added: 0, removed: 0, changed: 0, equal: 0, changes: [] };
  function record(kind: DataChange['kind'], count: number, from: Row | null, to: Row | null) {
    diff[kind] += count;
    if (count <= 0 || diff.changes.length >= 100) return;
    const values = heading.map(i => ({ value: (from ?? to!)[i] }));
    const change = { kind, key: values, before: from?.map(value => ({ value })) ?? null, after: to?.map(value => ({ value })) ?? null };
    for (let i = 0; i < count && diff.changes.length < 100; i++) diff.changes.push(change);
  }

  for (const [id, { row, count }] of previous) {
    const match = current.get(id);
    if (!match) {
      record('removed', count, row, null);
      continue;
    }
    current.delete(id);
    if (selectedKey.length && row.some((value, i) => value !== match.row[i])) record('changed', 1, row, match.row);
    else diff.equal += Math.min(count, match.count);
    if (count > match.count) record('removed', count - match.count, row, null);
    if (count < match.count) record('added', match.count - count, null, match.row);
  }
  for (const { row, count } of current.values()) record('added', count, null, row);

  const leftSet = new Set(allShared.map(column => column.before));
  const rightSet = new Set(allShared.map(column => column.after));
  return {
    diff,
    onlyBefore: before.columns.filter((_, i) => !leftSet.has(i)),
    onlyAfter: after.columns.filter((_, i) => !rightSet.has(i)),
  };
}
