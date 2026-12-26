import type * as Monaco from 'monaco-editor/esm/vs/editor/editor.api';
import { searchObjects } from '../../ipc/client';
import { quoteIdentifier } from '../explorer/objectSearch';

const keywords = ['SELECT', 'FROM', 'WHERE', 'JOIN', 'LEFT JOIN', 'ON', 'AS', 'GROUP BY', 'HAVING', 'ORDER BY', 'LIMIT', 'OFFSET', 'WITH', 'UNION', 'DISTINCT', 'RETURNING', 'INSERT INTO', 'UPDATE', 'DELETE FROM', 'CREATE TABLE', 'EXPLAIN', 'BEGIN', 'COMMIT', 'ROLLBACK', 'NULL', 'IS NOT NULL', 'COUNT', 'SUM'];

export function registerCompletion(monaco: typeof Monaco, getConnection: () => string | undefined) {
  return monaco.languages.registerCompletionItemProvider('sql', { triggerCharacters: ['.'], async provideCompletionItems(model, position, _context, token) {
    const word = model.getWordUntilPosition(position);
    const range = new monaco.Range(position.lineNumber, word.startColumn, position.lineNumber, word.endColumn);
    const before = model.getLineContent(position.lineNumber).slice(0, word.startColumn - 1);
    const qualifier = /(?:"((?:[^"]|"")*)"|([\w$]+))\.\s*$/.exec(before);
    const scope = qualifier?.[1]?.replaceAll('""', '"') ?? qualifier?.[2]?.toLowerCase();
    const suggestions: Monaco.languages.CompletionItem[] = scope ? [] : keywords.map(label => ({ label, range, insertText: label, kind: monaco.languages.CompletionItemKind.Keyword, sortText: `1${label}` }));
    const id = getConnection();
    if (!id) return { suggestions };
    const objects = await searchObjects([id], word.word || scope || '').catch(() => []);
    if (token.isCancellationRequested) return { suggestions: [] };
    for (const object of objects) {
      if (scope && scope !== object.schema && scope !== object.relation) continue;
      suggestions.push({ label: object.name, range, insertText: quoteIdentifier(object.name),
        kind: object.kind === 'column' ? monaco.languages.CompletionItemKind.Field : monaco.languages.CompletionItemKind.Reference,
        detail: [object.kind, object.schema, object.relation, object.dataType].filter(Boolean).join(' · '), sortText: `0${object.name}` });
    }
    return { suggestions };
  } });
}
