import type { EditValues, Engine, TableColumn, TablePage } from '../../ipc/contracts';
import { numberText } from '../results/gridModel';
import { parseJsonDocument } from '../results/jsonDocument';
import type { PendingEdit } from './EditDiff';

const maxBytes = 2 * 1024 * 1024;
const maxCells = 10_000;
export const maxTableEdits = 200;
type Input = string | null;
type Issue = 'syntax' | 'outside' | 'limit' | 'locked' | 'type';

export interface PasteTarget {
  page: TablePage;
  changes: PendingEdit[];
  rows: number[];
  columns: number[];
  engine: Engine;
  insert?: boolean;
}

export interface PastePlan {
  changes: PendingEdit[];
  width: number;
  height: number;
  issue?: Issue;
  at?: { row: number; column: number };
}

function parseTsv(text: string): string[][] {
  const rows: string[][] = [];
  let row: string[] = [];
  let index = 0;
  do {
    let value = '';
    if (text[index] === '"') {
      const parts: string[] = [];
      for (;;) {
        const end = text.indexOf('"', ++index);
        if (end < 0) throw 'syntax';
        parts.push(text.slice(index, end));
        index = end + 1;
        if (text[index] !== '"') break;
        parts.push('"');
      }
      value = parts.join('');
      if (index < text.length && !/[\t\r\n]/.test(text[index])) throw 'syntax';
    } else {
      const start = index;
      while (index < text.length && !/[\t\r\n]/.test(text[index])) index++;
      value = text.slice(start, index);
    }
    row.push(value);
    const separator = text[index++];
    if (separator === '\t') continue;
    if (separator === '\r' && text[index] === '\n') index++;
    rows.push(row);
    row = [];
  } while (index < text.length || row.length);
  return rows;
}

function valueMatches(column: TableColumn, value: Input, engine: Engine) {
  const declared = column.dataType?.toLowerCase() ?? '';
  const type = engine === 'mysql' ? declared.split(/[( ]/, 1)[0] : column.inputType?.toLowerCase() ?? '';
  if (value === null) return column.nullable;
  if (type === 'bool' || type === 'boolean') return /^(true|false)$/i.test(value);
  if (/^jsonb?$/.test(type) || /^jsonb?$/.test(declared)) return parseJsonDocument(value).issue === undefined;
  if (engine === 'sqlite') {
    return !/int|real|floa|doub/.test(declared) || /^[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:e[+-]?\d+)?$/i.test(value) && Number.isFinite(Number(value));
  }
  const integer = /^(?:u?int(?:eger|[248])?|tinyint|smallint|mediumint|bigint)(?: unsigned)?$/i.exec(type);
  if (integer) {
    if (!/^[+-]?\d+$/.test(value) || value.length > 64) return false;
    const bits = BigInt(({ tinyint: 8, smallint: 16, mediumint: 24, int: 32, integer: 32, bigint: 64,
      int2: 16, int4: 32, int8: 64 } as Record<string, number>)[type] ?? 64);
    const unsigned = declared.includes('unsigned');
    const max = 1n << (unsigned ? bits : bits - 1n);
    const number = BigInt(value);
    return number >= (unsigned ? 0n : -max) && number < max;
  }
  if (/^(?:numeric|decimal|float[48]?|real|double(?: precision)?)$/.test(type)) return numberText.test(value);
  if (type === 'uuid') return /^[\da-f]{8}(?:-[\da-f]{4}){3}-[\da-f]{12}$/i.test(value);
  return true;
}

export function planPaste(text: string, target: PasteTarget): PastePlan {
  if (text.length > maxBytes || new TextEncoder().encode(text).length > maxBytes) {
    return { changes: [], width: 0, height: 0, issue: 'limit' };
  }
  try { return planMatrix(parseTsv(text), target); }
  catch (error) {
    if (error !== 'syntax') throw error;
    return { changes: [], width: 0, height: 0, issue: 'syntax' };
  }
}

export function planMatrix(matrix: readonly (readonly Input[])[], target: PasteTarget): PastePlan {
  const width = matrix[0]?.length ?? 0;
  const height = matrix.length;
  const rejected = (issue: Issue, row?: number, column?: number): PastePlan =>
    ({ changes: [], width, height, issue, at: row === undefined ? undefined : { row, column: column ?? 0 } });
  if (!width || matrix.some(row => row.length !== width)) return rejected('syntax');
  if (width * height > maxCells || height > maxTableEdits) return rejected('limit');
  if (width > target.columns.length || (!target.insert && height > target.rows.length)) return rejected('outside');
  if (target.insert && !target.page.canInsert) return rejected('locked');
  const encoder = new TextEncoder();
  let bytes = 0;

  const pending = new Map(target.changes.map(change => [change.row, change.operation]));
  let nextInsert = Math.min(0, ...pending.keys()) - 1;
  for (const [index, input] of matrix.entries()) {
    const row = target.insert ? nextInsert-- : target.rows[index];
    const original = target.page.rows[row];
    const previous = pending.get(row);
    if (!target.insert && previous?.kind !== 'insert' && (!target.page.canUpdate || !original?.identity || previous?.kind === 'delete')) {
      return rejected('locked', index);
    }
    const values: EditValues = Object.assign(Object.create(null), previous?.kind === 'update' || previous?.kind === 'insert' ? previous.values : {});
    for (const [position, value] of input.entries()) {
      if (value !== null) {
        if (value.length > maxBytes) return rejected('limit', index, position);
        bytes += encoder.encode(value).length;
        if (bytes > maxBytes) return rejected('limit', index, position);
      }
      const ordinal = target.columns[position];
      const column = target.page.table.columns[ordinal];
      if (!column?.editable || original?.binary?.includes(ordinal)) return rejected('locked', index, position);
      if (!valueMatches(column, value, target.engine)) return rejected('type', index, position);
      if (original?.cells[ordinal] === value) delete values[column.name];
      else values[column.name] = value;
    }
    if (target.insert || previous?.kind === 'insert') pending.set(row, { kind: 'insert', values });
    else if (Object.keys(values).length) pending.set(row, { kind: 'update', identity: original.identity!, values });
    else pending.delete(row);
  }
  if (pending.size > maxTableEdits) return rejected('limit');
  return { changes: Array.from(pending, ([row, operation]) => ({ row, operation })), width, height };
}
