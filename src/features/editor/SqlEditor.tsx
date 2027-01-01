import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import * as monaco from 'monaco-editor/editor';
import 'monaco-editor/features/find/register';
import 'monaco-editor/features/hover/register';
import 'monaco-editor/features/codeAction/register';
import 'monaco-editor/editor/contrib/suggest/browser/suggestController';
import 'monaco-editor/languages/definitions/sql/register';
import 'monaco-editor/languages/definitions/mysql/register';
import EditorWorker from 'monaco-editor/editor/editor.worker?worker';
import { useMessage } from '../../app/strings';
import { catalogRevision, desktopAvailable, sqlOutline } from '../../ipc/client';
import { errorMessage, type Engine, type SqlDiagnostic, type SqlOutlineEntry, type StatementSpan, type TextSelection } from '../../ipc/contracts';
import { registerCompletion } from './completion';
import { registerSqlHover } from './hover';
import { acceptDiagnostics, analyzeSql, applyFix, editorStamp, lintDelay, lintOwner, lintSize, registerSqlActions, type FixPreview, type LintResult } from './lint';
import { SqlOutline } from './SqlOutline';
import { SqlProblems } from './SqlProblems';
import './sqlAnalysis.css';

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
  tools?: boolean;
  catalogEpoch?: number;
  diagnostics?: SqlDiagnostic[];
  span?: StatementSpan;
  issue?: { offset: number; message: string };
  readOnly?: boolean;
  onEdit: (id: string, text: string) => void;
  onSelection: (id: string, selection: TextSelection) => void;
}

export default function SqlEditor(props: Props) {
  const t = useMessage();
  const host = useRef<HTMLDivElement>(null);
  const editor = useRef<monaco.editor.IStandaloneCodeEditor | null>(null);
  const decorations = useRef<monaco.editor.IEditorDecorationsCollection | null>(null);
  const models = useRef(new Map<string, ModelState>());
  const activeId = useRef<string | null>(null);
  const callbacks = useRef(props);
  const translate = useRef(t);
  const [panel, setPanel] = useState<'problems' | 'outline'>();
  const [lintEnabled, setLintEnabled] = useState(() => localStorage.getItem('rowquill.lint') !== 'off');
  const [lint, setLint] = useState<LintResult>();
  const [lintError, setLintError] = useState('');
  const [outline, setOutline] = useState<SqlOutlineEntry[]>();
  const [outlineError, setOutlineError] = useState('');
  const [preview, setPreview] = useState<FixPreview>();
  const [previewError, setPreviewError] = useState('');
  const [previewBusy, setPreviewBusy] = useState(false);
  const currentPreview = useRef<FixPreview | undefined>(undefined);
  const previewButton = useRef<HTMLButtonElement>(null);
  const tools = props.tools && desktopAvailable;
  const large = props.text.length > lintSize || (props.text.length > lintSize / 3 && new TextEncoder().encode(props.text).length > lintSize);

  function showPreview(value: FixPreview | undefined) {
    currentPreview.current = value;
    setPreview(value);
    setPreviewError('');
    setPreviewBusy(false);
  }

  // Layout effects: a passive one could run after the next keystroke and undo it with stale props.
  useLayoutEffect(() => { callbacks.current = props; translate.current = t; });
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
      registerSqlHover(monaco, () => callbacks.current.connectionId, () => callbacks.current.engine ?? 'postgres', model => editor.current?.getModel() === model, value => translate.current(value)),
      ...(tools ? [registerSqlActions(monaco, widget, () => callbacks.current, showPreview, value => translate.current(value))] : []),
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
  }, [tools]);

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
  }, [props.tabId, props.tabIds, props.text, props.selection, props.language, tools]);

  useLayoutEffect(() => {
    editor.current?.trigger('rowquill.scope', 'hideSuggestWidget', null);
    editor.current?.trigger('rowquill.scope', 'editor.action.hideHover', null);
  }, [props.connectionId, props.engine, props.catalogEpoch]);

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

  useEffect(() => {
    setLint(undefined);
    setLintError('');
    const widget = editor.current;
    const model = widget?.getModel();
    if (!tools || !widget || !model) return;
    if (!lintEnabled || props.readOnly || large) return;
    const version = model.getVersionId();
    let alive = true;
    const owns = () => alive && widget.getModel() === model && !model.isDisposed() && model.getVersionId() === version;
    const timer = window.setTimeout(() => {
      if (!owns()) return;
      void analyzeSql(model, 0, true, () => callbacks.current, owns).then(result => {
        if (!result || !owns()) return;
        setLint(result);
        const severity = { error: monaco.MarkerSeverity.Error, warning: monaco.MarkerSeverity.Warning, info: monaco.MarkerSeverity.Info };
        monaco.editor.setModelMarkers(model, lintOwner, result.report.issues.map(issue => ({
          ...monaco.Range.fromPositions(model.getPositionAt(issue.startUtf16), model.getPositionAt(issue.endUtf16)),
          severity: severity[issue.severity], code: issue.code, source: lintOwner, message: translate.current(issue.message), modelVersionId: version,
        })));
      }).catch(error => { if (owns()) setLintError(errorMessage(error)); });
    }, lintDelay);
    return () => {
      alive = false;
      window.clearTimeout(timer);
      if (!model.isDisposed()) monaco.editor.setModelMarkers(model, lintOwner, []);
    };
  }, [tools, lintEnabled, large, props.readOnly, props.text, props.tabId, props.connectionId, props.engine, props.catalogEpoch]);

  useEffect(() => {
    setOutline(undefined);
    setOutlineError('');
    if (!tools || panel !== 'outline') return;
    let alive = true;
    const timer = window.setTimeout(() => {
      const model = editor.current?.getModel();
      if (!model) return;
      const version = model.getVersionId();
      const current = () => alive && !model.isDisposed() && model.getVersionId() === version && editor.current?.getModel() === model;
      void sqlOutline(model.getValue(), props.engine ?? 'postgres').then(entries => { if (current()) setOutline(entries); })
        .catch(error => { if (current()) setOutlineError(errorMessage(error)); });
    }, 120);
    return () => { alive = false; window.clearTimeout(timer); };
  }, [tools, panel, props.text, props.tabId, props.engine]);

  useEffect(() => { if (preview) previewButton.current?.focus(); }, [preview]);

  function jump(start: number, end = start) {
    const widget = editor.current;
    const model = widget?.getModel();
    if (!widget || !model) return;
    const range = monaco.Range.fromPositions(model.getPositionAt(start), model.getPositionAt(end));
    widget.setSelection(range);
    widget.revealRangeInCenterIfOutsideViewport(range);
    widget.focus();
  }

  async function updatePreview(value: FixPreview, apply: boolean) {
    const widget = editor.current;
    const model = widget?.getModel();
    if (!widget || !model || callbacks.current.readOnly) return;
    const owns = () => currentPreview.current === value && editor.current?.getModel() === model && !callbacks.current.readOnly;
    setPreviewBusy(true);
    setPreviewError('');
    try {
      if (apply) {
        const generation = await catalogRevision();
        if (!owns()) return;
        if (!acceptDiagnostics(value.stamp, editorStamp(model, callbacks.current, generation)) || !applyFix(monaco, widget, value.fix)) {
          setPreviewError(t('SQL or metadata changed. Refresh the preview.'));
          return;
        }
        showPreview(undefined);
        widget.focus();
      } else {
        const offset = model.getOffsetAt(model.getPositionAt(value.fix.edits[0].startUtf16));
        const latest = await analyzeSql(model, offset, false, () => callbacks.current, owns);
        const fix = latest?.report.issues.flatMap(issue => issue.fixes).find(item => item.label === value.fix.label);
        if (latest && fix) showPreview({ stamp: latest.stamp, fix });
        else if (owns()) setPreviewError(t('This SQL action is no longer available.'));
      }
    } catch (error) { if (owns()) setPreviewError(t(errorMessage(error))); }
    finally { if (currentPreview.current === value) setPreviewBusy(false); }
  }

  const model = editor.current?.getModel();
  const currentLint = lint && model && acceptDiagnostics(lint.stamp, editorStamp(model, props, lint.stamp.catalogGeneration)) ? lint : undefined;
  const previewStale = preview && (!model || props.readOnly || !acceptDiagnostics(preview.stamp, editorStamp(model, props, preview.stamp.catalogGeneration)));
  if (!tools) return <div className="sql-editor-host" ref={host} />;
  return <div className="sql-editor-frame">
    <div className="sql-editor-host" ref={host} />
    {tools && <div className="sql-analysis-toolbar">
      <button type="button" className="quiet-button" aria-pressed={panel === 'problems'} onClick={() => setPanel(panel === 'problems' ? undefined : 'problems')}>{t('Problems')}{!!currentLint?.report.issues.length && <small>{currentLint.report.issues.length}</small>}</button>
      <button type="button" className="quiet-button" aria-pressed={panel === 'outline'} onClick={() => setPanel(panel === 'outline' ? undefined : 'outline')}>{t('Outline')}</button>
      <button type="button" className="quiet-button" disabled={props.readOnly} onClick={() => {
        editor.current?.focus(); editor.current?.trigger('rowquill.quickFix', 'editor.action.quickFix', null);
      }}>{t('Quick Fix')}</button>
    </div>}
    {tools && panel === 'problems' && <SqlProblems enabled={lintEnabled} large={large} report={currentLint?.report} error={lintError}
      cursor={Math.min(props.selection.anchorUtf16, props.selection.focusUtf16)} onJump={jump} onToggle={enabled => {
        localStorage.setItem('rowquill.lint', enabled ? 'on' : 'off'); setLintEnabled(enabled);
      }} onFix={fix => { if (currentLint) showPreview({ fix, stamp: currentLint.stamp }); }} />}
    {tools && panel === 'outline' && <SqlOutline entries={outline} error={outlineError} cursor={props.selection.focusUtf16} onJump={jump} />}
    {preview && <section className="sql-analysis-panel sql-fix-preview" aria-label={t('SQL action preview')} onKeyDown={event => {
      if (event.key === 'Escape') { event.stopPropagation(); showPreview(undefined); editor.current?.focus(); }
    }}>
      <strong>{t(preview.fix.label)}</strong>
      <div className="sql-fix-changes">{preview.fix.edits.map(edit => <div key={edit.startUtf16}><del>{edit.original}</del><ins>{edit.replacement}</ins></div>)}</div>
      {(previewStale || previewError) && <p role="alert">{previewError || t('SQL or metadata changed. Refresh the preview.')}</p>}
      <div className="sql-analysis-controls">
        <button type="button" ref={previewButton} className="primary-button" disabled={previewStale || previewBusy || !!previewError} onClick={() => void updatePreview(preview, true)}>{t('Apply SQL fix')}</button>
        <button type="button" className="quiet-button" disabled={previewBusy} onClick={() => void updatePreview(preview, false)}>{t('Refresh preview')}</button>
        <button type="button" className="quiet-button" onClick={() => { showPreview(undefined); editor.current?.focus(); }}>{t('Close')}</button>
      </div>
    </section>}
  </div>;
}
