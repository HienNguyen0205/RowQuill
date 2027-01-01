import type * as Monaco from 'monaco-editor/editor';
import { cancelSqlHover, catalogRevision, describeSqlSymbol, desktopAvailable } from '../../ipc/client';
import type { Engine, HoverInfo } from '../../ipc/contracts';

const entryKinds = { primaryKey: 'Primary key', foreignKey: 'Foreign key', index: 'Index', constraint: 'Constraint' };

export function hoverContent(info: HoverInfo, t: (message: string) => string = message => message): string {
  if (info.status === 'ambiguous') return t('This name matches more than one object. Qualify it to see its documentation.');
  if (info.status === 'unavailable') return t('Metadata is unavailable for this object. Check the connection and database permissions.');
  const lines = [info.title];
  if (info.dataType) lines.push(`${t('Type')}: ${info.dataType}`);
  if (info.nullable !== null) lines.push(t(info.nullable ? 'Nullable' : 'Not nullable'));
  if (info.defaultValue !== null) lines.push(`${t('Default')}: ${info.defaultValue}`);
  if (info.comment) lines.push('', info.comment);
  for (const entry of info.entries) {
    lines.push(`${t(entryKinds[entry.kind])}${entry.name ? ` ${entry.name}` : ''}: ${entry.text}`);
  }
  if (info.restricted) lines.push('', t('Database permissions hide some metadata.'));
  const plainText = lines.join('\n');
  // A fence longer than any run of backticks keeps database text literal.
  const fence = '`'.repeat(Math.max(2, ...(plainText.match(/`+/g) ?? []).map(run => run.length)) + 1);
  return `${fence}text\n${plainText}\n${fence}`;
}

export function registerSqlHover(
  monaco: typeof Monaco,
  getConnection: () => string | undefined,
  getEngine: () => Engine,
  ownsModel: (model: Monaco.editor.ITextModel) => boolean,
  translate?: (message: string) => string,
) {
  return monaco.languages.registerHoverProvider(['sql', 'mysql'], {
    async provideHover(model, position, token) {
      const connectionId = getConnection();
      if (!desktopAvailable || !connectionId || !ownsModel(model)) return;
      const engine = getEngine();
      const version = model.getVersionId();
      const cursorUtf16 = model.getOffsetAt(position);
      const text = model.getValue();
      const current = () => !token.isCancellationRequested && !model.isDisposed() && ownsModel(model)
        && model.getVersionId() === version && getConnection() === connectionId && getEngine() === engine;
      let canceled: Monaco.IDisposable | undefined;
      try {
        const generation = await catalogRevision();
        if (!current()) return;
        const requestId = crypto.randomUUID();
        canceled = token.onCancellationRequested(() => { void cancelSqlHover(requestId).catch(() => {}); });
        const result = await describeSqlSymbol({ text, cursorUtf16, connectionId, catalogGeneration: generation }, engine, requestId);
        if (!result || !current() || await catalogRevision() !== generation || !current()) return;
        return {
          range: monaco.Range.fromPositions(model.getPositionAt(result.startUtf16), model.getPositionAt(result.endUtf16)),
          contents: [{ value: hoverContent(result, translate), isTrusted: false, supportHtml: false, supportThemeIcons: false }],
        };
      } catch {
        return;
      } finally {
        canceled?.dispose();
      }
    },
  });
}
