import type { Engine, Row } from '../../ipc/contracts';

export type TextResultFormat = 'json' | 'markdown' | 'insert';
export type ResultExportFormat = TextResultFormat | 'csv' | 'xlsx';
export const resultFormatLabels = { csv: 'CSV', json: 'JSON', markdown: 'Markdown', insert: 'SQL INSERT' } as const;

type BinaryTest = (row: number, column: number) => boolean;

export interface InsertTarget { engine: Engine; schema: string; table: string }

function jsonKeys(columns: string[]) {
  const keys = columns.map((name, index) => name || `column_${index + 1}`);
  const reserved = new Set(keys);
  const used = new Set<string>();
  return keys.map(key => {
    let name = key;
    if (used.has(name)) {
      let suffix = 2;
      do { name = key + '_' + suffix++; } while (reserved.has(name) || used.has(name));
    }
    used.add(name);
    return name;
  });
}

function markdownCell(text: string) {
  return text.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;')
    .replace(/[\\|`*_[\]~]/g, '\\$&')
    .replace(/\r\n|\r|\n/g, '<br>');
}

function identifier(name: string, engine: Engine) {
  const quote = engine === 'mysql' ? '`' : '"';
  return quote + name.replaceAll(quote, quote + quote) + quote;
}

function hex(text: string) {
  const bytes = new TextEncoder().encode(text);
  const chunks: string[] = [];
  for (let offset = 0; offset < bytes.length; offset += 8192) {
    chunks.push(Array.from(bytes.subarray(offset, offset + 8192), byte => byte.toString(16).padStart(2, '0')).join(''));
  }
  return chunks.join('');
}

function literal(value: string | null, engine: Engine, binary = false) {
  if (value === null) return 'NULL';
  if (binary) {
    if (!/^0x[0-9a-f]*$/.test(value)) throw new Error('SQL INSERT cannot include binary values larger than 64 KiB. Hide the affected columns or select other rows.');
    return engine === 'postgres' ? "decode('" + value.slice(2) + "', 'hex')" : "X'" + value.slice(2) + "'";
  }
  if (engine === 'mysql' && /[\\\0\x1a]/.test(value)) {
    // Hex keeps these bytes intact even when NO_BACKSLASH_ESCAPES is enabled.
    return "CONVERT(X'" + hex(value) + "' USING utf8mb4)";
  }
  if (engine === 'sqlite' && value.includes('\0')) return "CAST(X'" + hex(value) + "' AS TEXT)";
  if (engine === 'postgres' && value.includes('\0')) throw new Error('PostgreSQL text cannot contain a zero byte.');
  const text = value.replaceAll("'", "''");
  return engine === 'postgres' && value.includes('\\')
    ? "E'" + text.replaceAll('\\', '\\\\') + "'"
    : "'" + text + "'";
}

function insertSql(columns: string[], rows: Row[], target: InsertTarget | undefined, isBinary?: BinaryTest) {
  if (!target?.table.trim() || target.table.includes('\0') || target.schema.includes('\0')) {
    throw new Error('Enter a valid destination table.');
  }
  const { engine, schema, table } = target;
  const unique = new Set(engine === 'postgres' ? columns : columns.map(column => column.toLowerCase()));
  if (columns.some(column => !column.trim() || column.includes('\0')) || unique.size !== columns.length) {
    throw new Error('SQL INSERT needs distinct column names. Alias or hide the affected columns.');
  }
  if (!rows.length) throw new Error('SQL INSERT needs at least one row.');
  const name = [schema, table].filter(part => part.trim()).map(part => identifier(part, engine)).join('.');
  const fields = columns.map(column => identifier(column, engine)).join(', ');
  const values = rows.map((row, index) => '(' + row.map((cell, column) => literal(cell, engine, isBinary?.(index, column))).join(', ') + ')');
  return 'INSERT INTO ' + name + ' (' + fields + ') VALUES\n' + values.join(',\n') + ';\n';
}

export function formatCells(format: TextResultFormat, columns: string[], rows: Row[], target?: InsertTarget, isBinary?: BinaryTest, isMasked?: BinaryTest) {
  if (format === 'insert') {
    if (isMasked && rows.some((row, y) => row.some((_, x) => isMasked(y, x)))) {
      throw new Error('SQL INSERT cannot include masked values. Hide the masked columns or select other cells.');
    }
    return insertSql(columns, rows, target, isBinary);
  }
  if (format === 'json') {
    const keys = jsonKeys(columns).map(key => JSON.stringify(key));
    const objects = rows.map((row, y) => '  {' + keys.map((key, x) => key + ': ' + JSON.stringify(isMasked?.(y, x) ? { kind: 'masked', display: row[x] ?? '••••' } : row[x] ?? null)).join(', ') + '}');
    return objects.length ? '[\n' + objects.join(',\n') + '\n]\n' : '[]';
  }
  const line = (cells: string[]) => '| ' + cells.map(markdownCell).join(' | ') + ' |';
  return [line(columns), line(columns.map(() => '---')), ...rows.map(row => line(row.map(value => value ?? 'NULL')))].join('\n') + '\n';
}
