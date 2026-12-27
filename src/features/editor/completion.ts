import type * as Monaco from 'monaco-editor/esm/vs/editor/editor.api';
import { catalogRevision, completeSql } from '../../ipc/client';

const keywords = ['SELECT', 'FROM', 'WHERE', 'JOIN', 'LEFT JOIN', 'ON', 'AS', 'GROUP BY', 'HAVING', 'ORDER BY', 'LIMIT', 'OFFSET', 'WITH', 'UNION', 'DISTINCT', 'RETURNING', 'INSERT INTO', 'UPDATE', 'DELETE FROM', 'CREATE TABLE', 'EXPLAIN', 'BEGIN', 'COMMIT', 'ROLLBACK', 'NULL', 'IS NOT NULL', 'COUNT', 'SUM'];

export function registerCompletion(monaco: typeof Monaco, getConnection: () => string | undefined, ownsModel: (model: Monaco.editor.ITextModel) => boolean) {
  return monaco.languages.registerCompletionItemProvider(['sql', 'mysql'], { triggerCharacters: ['.'], async provideCompletionItems(model, position, _context, token) {
    if (!ownsModel(model)) return { suggestions: [] };
    const word = model.getWordUntilPosition(position);
    const range = new monaco.Range(position.lineNumber, word.startColumn, position.lineNumber, word.endColumn);
    const before = model.getLineContent(position.lineNumber).slice(0, word.startColumn - 1);
    const qualifier = /(?:"((?:[^"]|"")*)"|([\w$]+))\.\s*$/.exec(before);
    const suggestions: Monaco.languages.CompletionItem[] = qualifier ? [] : keywords.map(label => ({ label, range, insertText: label, kind: monaco.languages.CompletionItemKind.Keyword, sortText: `1${label}` }));
    const id = getConnection();
    if (!id) return { suggestions };
    const version = model.getVersionId();
    const text = model.getValue();
    const cursorUtf16 = model.getOffsetAt(position);
    try {
      const generation = await catalogRevision();
      const items = await completeSql({ text, cursorUtf16, connectionId: id, catalogGeneration: generation });
      if (token.isCancellationRequested || model.isDisposed() || model.getVersionId() !== version || id !== getConnection() || await catalogRevision() !== generation) return { suggestions: [] };
      for (const item of items) {
        const start = model.getPositionAt(item.startUtf16);
        const end = model.getPositionAt(item.endUtf16);
        suggestions.push({ label: item.label, range: new monaco.Range(start.lineNumber, start.column, end.lineNumber, end.column), insertText: item.insertText,
          kind: item.kind === 'column' ? monaco.languages.CompletionItemKind.Field : monaco.languages.CompletionItemKind.Reference,
          detail: item.kind, sortText: `0${item.label}` });
      }
    } catch { if (token.isCancellationRequested || model.isDisposed() || model.getVersionId() !== version || id !== getConnection()) return { suggestions: [] }; }
    return { suggestions };
  } });
}
