import type { Engine, Row } from '../../ipc/contracts';

export type TextResultFormat = 'json' | 'markdown' | 'insert';
export const resultFormatLabels = { csv: 'CSV', json: 'JSON', markdown: 'Markdown', insert: 'SQL INSERT' } as const;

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

function literal(value: string | null, engine: Engine) {
  if (value === null) return 'NULL';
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

function insertSql(columns: string[], rows: Row[], target: InsertTarget | undefined) {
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
  const values = rows.map(row => '(' + row.map(cell => literal(cell, engine)).join(', ') + ')');
  return 'INSERT INTO ' + name + ' (' + fields + ') VALUES\n' + values.join(',\n') + ';\n';
}

export function formatCells(format: TextResultFormat, columns: string[], rows: Row[], target?: InsertTarget) {
  if (format === 'insert') return insertSql(columns, rows, target);
  if (format === 'json') {
    const keys = jsonKeys(columns).map(key => JSON.stringify(key));
    const objects = rows.map(row => '  {' + keys.map((key, index) => key + ': ' + JSON.stringify(row[index] ?? null)).join(', ') + '}');
    return objects.length ? '[\n' + objects.join(',\n') + '\n]\n' : '[]';
  }
  const line = (cells: string[]) => '| ' + cells.map(markdownCell).join(' | ') + ' |';
  return [line(columns), line(columns.map(() => '---')), ...rows.map(row => line(row.map(value => value ?? 'NULL')))].join('\n') + '\n';
}
