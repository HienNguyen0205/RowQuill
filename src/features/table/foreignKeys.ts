import type { Engine, ForeignKeyShape, Row, TablePage } from '../../ipc/contracts';

interface Reference extends ForeignKeyShape {
  indices: number[];
  label: string;
}

export function indexForeignKeys(page: TablePage, engine: Engine) {
  const byColumn = new Map<number, Reference[]>();
  const normalize = (name: string) => engine === 'sqlite' ? name.replace(/[A-Z]/g, letter => letter.toLowerCase()) : name;
  const columns = new Map(page.table.columns.map((column, index) => [normalize(column.name), index]));
  for (const key of page.foreignKeys ?? []) {
    if (!key.columns.length || key.columns.length !== key.targetColumns.length) continue;
    const indices = key.columns.map(name => columns.get(normalize(name)) ?? -1);
    if (indices.some(index => !page.table.columns[index]?.inputType)) continue;
    const target = [key.target.schema, key.target.name].filter(Boolean).join('.');
    const reference = { ...key, indices, label: `${target} (${key.targetColumns.join(', ')})` };
    for (const index of indices) {
      const entries = byColumn.get(index) ?? [];
      entries.push(reference);
      byColumn.set(index, entries);
    }
  }
  return byColumn;
}

export function referencesForCell(index: ReturnType<typeof indexForeignKeys>, row: Row, column: number) {
  return index.get(column)?.filter(({ indices }) => indices.every(id => row[id] != null)) ?? [];
}

export function filtersForKey({ targetColumns, indices }: Reference, row: Row) {
  return targetColumns.map((column, index) => ({ column, value: row[indices[index]] }));
}
