import { useEffect, useLayoutEffect, useRef } from 'react';
import * as monaco from 'monaco-editor/editor';
import 'monaco-editor/features/find/register';
import 'monaco-editor/features/hover/register';
import 'monaco-editor/editor/contrib/suggest/browser/suggestController';
import 'monaco-editor/languages/definitions/sql/register';
import 'monaco-editor/languages/definitions/mysql/register';
import EditorWorker from 'monaco-editor/editor/editor.worker?worker';
import type { Engine, SqlDiagnostic, StatementSpan, TextSelection } from '../../ipc/contracts';
import { registerCompletion } from './completion';

const revealedIssues = new WeakSet<object>();

const environment = globalThis as typeof globalThis & { MonacoEnvironment?: { getWorker: () => Worker } };
environment.MonacoEnvironment = { getWorker: () => new EditorWorker() };

monaco.editor.defineTheme('rowquill-dark', {
  base: 'vs-dark', inherit: true,
  rules: [{ token: 'keyword', foreground: '7FCFEA' }, { token: 'string', foreground: 'D8BD82' }, { token: 'comment', foreground: 'a9bbcd' }],
  colors: { 'editor.background': '#0e171b', 'editor.foreground': '#e6f0f0', 'editor.lineHighlightBackground': '#16232a', 'editorLineNumber.foreground': '#788a9e', 'editorLineNumber.activeForeground': '#a9bbcd', 'editorCursor.foreground': '#5ee0ca', 'editor.selectionBackground': '#1f4a4d' },
});

monaco.editor.defineTheme('rowquill-light', {
  base: 'vs', inherit: true,
  rules: [{ token: 'keyword', foreground: '095b89' }, { token: 'string', foreground: '85581b' },
    { token: 'comment', foreground: '006800' }, { token: 'number', foreground: '09653c' }],
  colors: { 'editor.background': '#ffffff', 'editor.foreground': '#132227', 'editor.lineHighlightBackground': '#edf3f3', 'editorCursor.foreground': '#066a60', 'editor.selectionBackground': '#c8ece8' },
});

interface ModelState { model: monaco.editor.ITextModel; view: monaco.editor.ICodeEditorViewState | null }
interface Props {
  tabId: string;
  tabIds: readonly string[];
  text: string;
  selection: TextSelection;
  theme: 'light' | 'dark';
  language?: 'sql' | 'mysql';
  connectionId?: string;
  engine?: Engine;
  diagnostics?: SqlDiagnostic[];
  span?: StatementSpan;
  issue?: { offset: number; message: string };
  readOnly?: boolean;
  onEdit: (id: string, text: string) => void;
  onSelection: (id: string, selection: TextSelection) => void;
}

export default function SqlEditor(props: Props) {
  const host = useRef<HTMLDivElement>(null);
  const editor = useRef<monaco.editor.IStandaloneCodeEditor | null>(null);
  const decorations = useRef<monaco.editor.IEditorDecorationsCollection | null>(null);
  const models = useRef(new Map<string, ModelState>());
  const activeId = useRef<string | null>(null);
  const callbacks = useRef(props);

  // Layout effects: a passive one could run after the next keystroke and undo it with stale props.
  useLayoutEffect(() => { callbacks.current = props; });
  useLayoutEffect(() => {
    if (!host.current) return;
    const widget = monaco.editor.create(host.current, {
      model: null, ariaLabel: 'SQL editor input', fontFamily: 'Cascadia Mono, Consolas, monospace',
      fontSize: 14, lineHeight: 23, minimap: { enabled: false }, automaticLayout: true,
      padding: { top: 14, bottom: 12 }, scrollBeyondLastLine: false, tabSize: 2,
      fontLigatures: false, renderLineHighlight: 'all', wordWrap: 'off',
      overviewRulerBorder: false, fixedOverflowWidgets: true, accessibilitySupport: 'auto',
      editContext: false, // The app focuses the editor through its textarea.
    });
    editor.current = widget;
    decorations.current = widget.createDecorationsCollection();
    const subscriptions = [
      registerCompletion(monaco, () => callbacks.current.connectionId, () => callbacks.current.engine ?? 'postgres', model => editor.current?.getModel() === model && !callbacks.current.readOnly),
      widget.onDidChangeModelContent(() => {
        if (activeId.current) callbacks.current.onEdit(activeId.current, widget.getValue());
      }),
      widget.onDidChangeCursorSelection(() => {
        const model = widget.getModel();
        const selection = widget.getSelection();
        if (!model || !selection || !activeId.current) return;
        callbacks.current.onSelection(activeId.current, {
          anchorUtf16: model.getOffsetAt(selection.getSelectionStart()),
          focusUtf16: model.getOffsetAt(selection.getPosition()),
        });
      }),
    ];
    const liveModels = models.current;
    return () => {
      for (const subscription of subscriptions) subscription.dispose();
      widget.dispose();
      for (const entry of liveModels.values()) entry.model.dispose();
      liveModels.clear();
      activeId.current = null;
      editor.current = null;
    };
  }, []);

  useLayoutEffect(() => {
    const widget = editor.current;
    if (!widget) return;
    if (activeId.current !== props.tabId) {
      const focusOnMount = activeId.current === null
        && host.current?.closest('.editor-panel') === document.activeElement;
      const previous = activeId.current ? models.current.get(activeId.current) : undefined;
      if (previous) previous.view = widget.saveViewState();
      let next = models.current.get(props.tabId);
      if (!next) {
        next = { model: monaco.editor.createModel(props.text, props.language ?? 'sql'), view: null };
        models.current.set(props.tabId, next);
      }
      activeId.current = props.tabId;
      widget.setModel(next.model);
      if (!performance.getEntriesByName('rowquill.editorReady').length) performance.mark('rowquill.editorReady');
      if (next.view) widget.restoreViewState(next.view);
      else {
        const anchor = next.model.getPositionAt(props.selection.anchorUtf16);
        const focus = next.model.getPositionAt(props.selection.focusUtf16);
        widget.setSelection(monaco.Selection.fromPositions(anchor, focus));
        widget.revealPositionInCenterIfOutsideViewport(focus);
      }
      if (focusOnMount) widget.focus();
    }
    const model = widget.getModel();
    const language = props.language ?? 'sql';
    if (model && model.getLanguageId() !== language) monaco.editor.setModelLanguage(model, language);
    if (model && model.getValue() !== props.text) {
      widget.pushUndoStop();
      widget.executeEdits('rowquill.workspace', [{ range: model.getFullModelRange(), text: props.text }]);
      widget.pushUndoStop();
    }
    const cursor = widget.getSelection();
    if (model && cursor && (model.getOffsetAt(cursor.getSelectionStart()) !== props.selection.anchorUtf16 || model.getOffsetAt(cursor.getPosition()) !== props.selection.focusUtf16)) {
      const focus = model.getPositionAt(props.selection.focusUtf16);
      widget.setSelection(monaco.Selection.fromPositions(model.getPositionAt(props.selection.anchorUtf16), focus));
      widget.revealPositionInCenterIfOutsideViewport(focus);
    }
    for (const [id, entry] of models.current) {
      if (!props.tabIds.includes(id)) { entry.model.dispose(); models.current.delete(id); }
    }
  }, [props.tabId, props.tabIds, props.text, props.selection, props.language]);

  useEffect(() => { editor.current?.updateOptions({ readOnly: props.readOnly ?? false }); }, [props.readOnly]);

  useEffect(() => { monaco.editor.setTheme(`rowquill-${props.theme}`); }, [props.theme]);
  useEffect(() => {
    const model = editor.current?.getModel();
    const range = props.span && model ? monaco.Range.fromPositions(model.getPositionAt(props.span.startUtf16), model.getPositionAt(props.span.endUtf16)) : null;
    decorations.current?.set(range ? [{ range, options: { inlineClassName: 'statement-highlight' } }] : []);
  }, [props.span, props.tabId]);

  useEffect(() => {
    const widget = editor.current;
    const model = widget?.getModel();
    if (!widget || !model) return;
    if (!props.issue) { monaco.editor.setModelMarkers(model, 'rowquill-query', []); return; }
    const position = model.getPositionAt(props.issue.offset);
    monaco.editor.setModelMarkers(model, 'rowquill-query', [{
      ...monaco.Range.fromPositions(position, model.getPositionAt(props.issue.offset + 1)),
      message: props.issue.message, severity: monaco.MarkerSeverity.Error,
    }]);
    if (!revealedIssues.has(props.issue)) {
      revealedIssues.add(props.issue);
      widget.setPosition(position);
      widget.revealPositionInCenterIfOutsideViewport(position);
    }
  }, [props.issue, props.tabId]);

  useEffect(() => {
    const model = editor.current?.getModel();
    if (!model) return;
    monaco.editor.setModelMarkers(model, 'rowquill-inspection', (props.diagnostics ?? []).map(issue => ({
      ...monaco.Range.fromPositions(model.getPositionAt(issue.startUtf16), model.getPositionAt(issue.endUtf16)),
      message: issue.message,
      severity: issue.code === 'parser' ? monaco.MarkerSeverity.Info : monaco.MarkerSeverity.Warning,
    })));
    return () => { if (!model.isDisposed()) monaco.editor.setModelMarkers(model, 'rowquill-inspection', []); };
  }, [props.diagnostics, props.tabId]);

  return <div className="sql-editor-host" ref={host} />;
}
