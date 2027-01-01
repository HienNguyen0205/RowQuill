import type { Engine, QueryTemplate } from '../../ipc/contracts';
import { quoteIdentifier } from '../explorer/objectSearch';

export type TemplateVariable = 'table' | 'column';

const defaultTemplates: QueryTemplate[] = [
  { id: 'builtin-browse', name: 'Browse a table', group: 'Built-in', engine: null, sql: 'SELECT *\nFROM {{table}}\nLIMIT 100;', shortcut: null },
  { id: 'builtin-lookup', name: 'Find a record', group: 'Built-in', engine: null, sql: 'SELECT *\nFROM {{table}}\nWHERE {{column}} = :value;', shortcut: null },
  { id: 'builtin-count', name: 'Count rows', group: 'Built-in', engine: null, sql: 'SELECT count(*) AS row_count\nFROM {{table}};', shortcut: null },
];

export const builtInTemplates = () => defaultTemplates.map(template => ({ ...template }));

function variables(source: string, engine: Engine) {
  const names: { name: TemplateVariable; start: number; end: number }[] = [];
  let index = 0;
  function close(delimiter: string, escaped: boolean, double: boolean) {
    while (index < source.length) {
      if (source[index] === '\\' && escaped) { index += 2; continue; }
      if (source.startsWith(delimiter, index)) {
        index += delimiter.length;
        if (!double || !source.startsWith(delimiter, index)) return;
        index += delimiter.length;
        continue;
      }
      index++;
    }
  }

  while (index < source.length) {
    const character = source[index];
    if (source.startsWith('--', index) || (engine === 'mysql' && character === '#')) {
      while (index < source.length && !['\r', '\n'].includes(source[index])) index++;
      continue;
    }
    if (source.startsWith('/*', index)) {
      index += 2;
      let depth = 1;
      while (index < source.length && depth) {
        if (source.startsWith('/*', index) && engine === 'postgres') { depth++; index += 2; }
        else if (source.startsWith('*/', index)) { depth--; index += 2; }
        else index++;
      }
      continue;
    }
    if (character === '$' && engine === 'postgres' && !/[\w$]/.test(source[index - 1] ?? ' ')) {
      const delimiter = /^\$(?:[A-Za-z_]\w*)?\$/.exec(source.slice(index))?.[0];
      if (delimiter) {
        index += delimiter.length;
        const end = source.indexOf(delimiter, index);
        index = end === -1 ? source.length : end + delimiter.length;
        continue;
      }
    }
    if (["'", '"', '\x60'].includes(character) || (character === '[' && engine === 'sqlite')) {
      const escaped = engine === 'mysql' || character === "'" && engine === 'postgres' && /[eE]/.test(source[index - 1] ?? ' ') && !/[\w$]/.test(source[index - 2] ?? ' ');
      index++;
      close(character === '[' ? ']' : character, escaped, character !== '[');
      continue;
    }
    if (source.startsWith('{{', index)) {
      const placeholder = /^\{\{\s*(table|column)\s*\}\}/.exec(source.slice(index));
      if (!placeholder) throw new Error('Use only {{table}} and {{column}} as template identifiers.');
      const end = index + placeholder[0].length;
      names.push({ name: placeholder[1] as TemplateVariable, start: index, end });
      index = end;
      continue;
    }
    index++;
  }
  return names;
}

export function variablesForTemplate(source: string, engine: Engine): TemplateVariable[] {
  return [...new Set(variables(source, engine).map(item => item.name))];
}

export function expandTemplate(source: string, identifiers: Partial<Record<TemplateVariable, string | string[]>>, engine: Engine): string {
  const substitutions: string[] = [];
  let start = 0;
  for (const token of variables(source, engine)) {
    const value = identifiers[token.name];
    const parts = typeof value === 'string' ? [value] : value;
    if (!parts?.length || parts.some(part => !part || part.includes('\0'))) throw new Error('Choose an object for each template identifier.');
    substitutions.push(source.slice(start, token.start), parts.map(part => quoteIdentifier(part, engine)).join('.'));
    start = token.end;
  }
  substitutions.push(source.slice(start));
  return substitutions.join('');
}
