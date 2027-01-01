import type * as Monaco from 'monaco-editor/editor';
import { catalogRevision, completeSql, desktopAvailable } from '../../ipc/client';
import type { Engine } from '../../ipc/contracts';

const keywords = ['SELECT', 'FROM', 'WHERE', 'JOIN', 'LEFT JOIN', 'ON', 'AS', 'GROUP BY', 'HAVING', 'ORDER BY', 'LIMIT', 'OFFSET', 'WITH', 'UNION', 'DISTINCT', 'RETURNING', 'INSERT INTO', 'UPDATE', 'DELETE FROM', 'CREATE TABLE', 'EXPLAIN', 'BEGIN', 'COMMIT', 'ROLLBACK', 'NULL', 'IS NOT NULL', 'COUNT', 'SUM'];

export function registerCompletion(monaco: typeof Monaco, getConnection: () => string | undefined, getEngine: () => Engine, ownsModel: (model: Monaco.editor.ITextModel) => boolean) {
  return monaco.languages.registerCompletionItemProvider(['sql', 'mysql'], { triggerCharacters: ['.', ' '], async provideCompletionItems(model, position, context, token) {
    if (!ownsModel(model)) return { suggestions: [] };
    const word = model.getWordUntilPosition(position);
    const range = new monaco.Range(position.lineNumber, word.startColumn, position.lineNumber, word.endColumn);
    const before = model.getLineContent(position.lineNumber).slice(0, word.startColumn - 1);
    const qualifier = /(?:"(?:[^"]|"")*"|`(?:[^`]|``)*`|\[[^\]]+\]|[\w$]+)\.\s*$/.test(before);
    const afterSpace = context.triggerCharacter === ' ';
    const suggestions: Monaco.languages.CompletionItem[] = qualifier || afterSpace ? [] : keywords.map(label => ({ label, range, insertText: label, kind: monaco.languages.CompletionItemKind.Keyword, sortText: `1${label}` }));
    const id = getConnection();
    if (!desktopAvailable) return { suggestions };
    const engine = getEngine();
    const version = model.getVersionId();
    const text = model.getValue();
    const cursorUtf16 = model.getOffsetAt(position);
    if (afterSpace && (!id || !/\bjoin\b/i.test(text.slice(0, cursorUtf16)))) return { suggestions };
    const current = () => !token.isCancellationRequested && !model.isDisposed() && model.getVersionId() === version
      && id === getConnection() && engine === getEngine() && ownsModel(model);
    try {
      const generation = await catalogRevision();
      if (!current()) return { suggestions: [] };
      const items = await completeSql({ text, cursorUtf16, connectionId: id ?? '', catalogGeneration: generation }, engine);
      if (!current()) return { suggestions: [] };
      const revision = await catalogRevision();
      if (!current() || revision !== generation) return { suggestions: [] };
      for (const item of items) {
        if (afterSpace && item.kind !== 'join') continue;
        const start = model.getPositionAt(item.startUtf16);
        const end = model.getPositionAt(item.endUtf16);
        suggestions.push({ label: item.label, range: new monaco.Range(start.lineNumber, start.column, end.lineNumber, end.column), insertText: item.insertText,
          kind: item.kind === 'column' ? monaco.languages.CompletionItemKind.Field : monaco.languages.CompletionItemKind.Reference,
          detail: item.detail ?? item.kind, sortText: `${item.kind === 'join' ? '0' : '1'}${item.label}` });
      }
      // The SQL completion backend caps results at 150 in sql_assist.rs.
      return { suggestions, incomplete: items.length >= 150 };
    } catch { if (!current()) return { suggestions: [] }; }
    return { suggestions };
  } });
}
