import type * as Monaco from 'monaco-editor/editor';
import { catalogRevision, inspectSql } from '../../ipc/client';
import type { Engine, SqlFix, SqlInspection } from '../../ipc/contracts';
import { applySqlEdits } from './sqlEdits';

export const lintOwner = 'rowquill-lint';
export const lintDelay = 350;
export const lintSize = 256 * 1024;

export interface EditorStamp {
  modelUri: string;
  modelVersion: number;
  connectionId: string;
  catalogGeneration: number;
  engine: Engine;
  catalogEpoch: number;
}

export function acceptDiagnostics(sent: EditorStamp, current: EditorStamp) {
  return sent.modelUri === current.modelUri && sent.modelVersion === current.modelVersion &&
    sent.connectionId === current.connectionId && sent.catalogGeneration === current.catalogGeneration &&
    sent.engine === current.engine && sent.catalogEpoch === current.catalogEpoch;
}

export interface AnalysisContext {
  connectionId?: string;
  engine?: Engine;
  catalogEpoch?: number;
  readOnly?: boolean;
}

export interface LintResult { stamp: EditorStamp; report: SqlInspection }
export interface FixPreview { stamp: EditorStamp; fix: SqlFix }

export function editorStamp(model: Monaco.editor.ITextModel, context: AnalysisContext, generation: number): EditorStamp {
  return { modelUri: model.uri.toString(), modelVersion: model.getVersionId(),
    connectionId: context.connectionId ?? '', engine: context.engine ?? 'postgres',
    catalogEpoch: context.catalogEpoch ?? 0, catalogGeneration: generation };
}

export async function analyzeSql(model: Monaco.editor.ITextModel, cursor: number, document: boolean,
  current: () => AnalysisContext, ownsModel: () => boolean): Promise<LintResult | undefined> {
  const before = editorStamp(model, current(), 0);
  const text = model.getValue();
  const generation = await catalogRevision();
  if (model.isDisposed() || !ownsModel() || !acceptDiagnostics(before, editorStamp(model, current(), 0))) return;
  const report = await inspectSql(text, cursor, before.engine, before.connectionId || undefined, { document, catalogGeneration: generation });
  const latest = await catalogRevision();
  const stamp = { ...before, catalogGeneration: generation };
  if (!model.isDisposed() && ownsModel() && acceptDiagnostics(stamp, editorStamp(model, current(), latest))) {
    return { stamp, report };
  }
}

export function registerSqlActions(monaco: typeof Monaco, widget: Monaco.editor.IStandaloneCodeEditor,
  current: () => AnalysisContext, showPreview: (preview: FixPreview) => void, translate: (text: string) => string) {
  const commandId = `rowquill.previewSqlFix.${widget.getId()}`;
  const command = monaco.editor.registerCommand(commandId, (_, preview: FixPreview) => {
    const model = widget.getModel();
    if (model && !current().readOnly && acceptDiagnostics(preview.stamp, editorStamp(model, current(), preview.stamp.catalogGeneration))) {
      showPreview(preview);
    }
  });
  let ready: { offset: number; result: LintResult } | undefined;
  const provider = monaco.languages.registerCodeActionProvider(['sql', 'mysql'], {
    async provideCodeActions(model, range, context, token) {
      const manual = context.trigger === monaco.languages.CodeActionTriggerType.Invoke;
      const owns = () => (manual || !token.isCancellationRequested) && widget.getModel() === model && !current().readOnly;
      if (!owns() || (!manual && !context.markers.some(marker => marker.source === lintOwner))) return undefined;
      try {
        const offset = model.getOffsetAt(range.getStartPosition());
        const kept = manual && ready?.offset === offset
          && acceptDiagnostics(ready.result.stamp, editorStamp(model, current(), ready.result.stamp.catalogGeneration)) ? ready.result : undefined;
        ready = undefined;
        const result = kept ?? await analyzeSql(model, offset, false, current, owns);
        if (!result) return undefined;
        if (token.isCancellationRequested) {
          // Monaco drops a slow manual request when a caret move or new markers refresh the lightbulb.
          const caret = widget.getSelection()?.getStartPosition();
          if (caret && model.getOffsetAt(caret) === offset && widget.hasTextFocus()) {
            ready = { offset, result };
            widget.trigger('rowquill.quickFix', 'editor.action.quickFix', null);
          }
          return undefined;
        }
        const actions = result.report.issues
          .flatMap(issue => (manual || (issue.startUtf16 <= offset && offset <= issue.endUtf16)) ? issue.fixes : [])
          .map(fix => ({ title: translate(fix.label), kind: 'quickfix',
            command: { id: commandId, title: translate(fix.label), arguments: [{ stamp: result.stamp, fix }] } }));
        return { actions, dispose() {} };
      } catch { return undefined; }
    },
  }, { providedCodeActionKinds: ['quickfix'] });
  return { dispose() { provider.dispose(); command.dispose(); } };
}

export function applyFix(monaco: typeof Monaco, widget: Monaco.editor.IStandaloneCodeEditor, fix: SqlFix) {
  const model = widget.getModel();
  const edits = [...fix.edits].sort((a, b) => a.startUtf16 - b.startUtf16 || a.endUtf16 - b.endUtf16);
  if (!model || !edits.length || applySqlEdits(model.getValue(), edits) === undefined) return false;
  widget.pushUndoStop();
  const applied = widget.executeEdits('rowquill.quickFix', edits.reverse().map(edit => ({
    range: monaco.Range.fromPositions(model.getPositionAt(edit.startUtf16), model.getPositionAt(edit.endUtf16)),
    text: edit.replacement,
  })));
  widget.pushUndoStop();
  return applied;
}
