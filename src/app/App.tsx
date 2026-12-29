import { Activity, CircleAlert, CircleHelp, Clock3, Database, FileCode2, FolderOpen, Moon, PanelLeft, Play, Plus, Save, Square, Sun, Table2, Workflow, X } from 'lucide-react';
import { lazy, Suspense, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { ConnectionDialog, removeConfirmation } from '../features/connections/ConnectionDialog';
import { PlpgsqlDebugger } from '../features/debugger/PlpgsqlDebugger';
import { connectionRequiresReconnect, engineNames, engineOf, environmentLabels } from '../features/connections/connections';
import { exportSqlText, importSqlText } from '../features/editor/sqlText';
import { sessionLabels, TransactionControls } from '../features/editor/TransactionControls';
import { SnippetsPanel } from '../features/editor/SnippetsPanel';
import { SqlIdeDialog, type IdeRequest } from '../features/editor/SqlIdeDialog';
import { applySqlEdits } from '../features/editor/sqlEdits';
import { ExplainConfirmation } from '../features/explain/ExplainPanel';
import { Explorer } from '../features/explorer/Explorer';
import { ObjectDetails } from '../features/explorer/ObjectDetails';
import { qualifiedName } from '../features/explorer/objectSearch';
import { HistoryPanel } from '../features/history/HistoryPanel';
import { CrossSource } from '../features/operations/CrossSource';
import { GitWorkspace } from '../features/operations/GitWorkspace';
import { ServerActivity } from '../features/operations/ServerActivity';
import { ResultsPreview } from '../features/results/ResultsPreview';
import { DataTools, type DataMode } from '../features/schema/DataTools';
import { SchemaTools, type SchemaMode } from '../features/schema/SchemaTools';
import { TableTab } from '../features/table/TableTab';
import { TableDialog } from '../features/table/EditDiff';
import { emptyResult, updateResult, type ResultState } from '../features/results/results';
import * as ipc from '../ipc/client';
import { errorMessage, type AppError, type Bookmark, type ConnectionProfile, type CredentialStorage, type ExplainMode, type ExplainPlan, type GitSelection, type HistoryItem, type ObjectRef, type ProductivitySettings, type QueryEvent, type QueryMode, type SessionStatus, type SqlDiagnostic, type SqlEdit, type SqlFile, type StatementSpan, type TextSelection, type TransactionAction, type WorkspaceDraft, type WorkspaceSnapshot } from '../ipc/contracts';
import { ActionRegistry, isMac, shortcutLabel } from './actions';
import { HelpPanel } from './HelpPanel';
import { KeymapSettings } from './KeymapSettings';
import { SplitWorkspace } from './SplitWorkspace';
import { WorkspaceShell } from './Shell';
import { LocaleContext, localizeMessage, localizedStrings, type Locale } from './strings';
import { defaultLayout, draftOf, holdsWork, normalizeLayout, sameWorkspace, workspaceWriter } from './workspaceModel';

const SqlEditor = lazy(() => import('../features/editor/SqlEditor'));
const example = 'SELECT 1 AS ready;';
const origin: TextSelection = { anchorUtf16: 0, focusUtf16: 0 };
const emptySettings: ProductivitySettings = { snippets: [], bookmarks: [], keymap: {} };

interface ConsoleTab extends WorkspaceDraft {
  result: ResultState;
  resultId?: string;
  resultSource?: string;
  issue?: { offset: number; message: string };
  preview?: boolean;
  restored?: boolean;
  status?: SessionStatus;
  plan?: ExplainPlan;
  runningTool?: boolean;
}

interface ActiveRun { id: string; started: boolean; cancelled: boolean; closed?: boolean }

function newTab(title: string, connectionId = '', text = ''): ConsoleTab {
  const imported = importSqlText(text);
  return { id: crypto.randomUUID(), title, savedText: imported.text, ...imported, connectionId, selection: origin, result: emptyResult };
}

export function App() {
  const [tabs, setTabs] = useState<ConsoleTab[]>(() => [newTab('Console 1', '', example)]);
  const [activeId, setActiveId] = useState(() => tabs[0].id);
  const [profiles, setProfiles] = useState<ConnectionProfile[]>([]);
  const [form, setForm] = useState<{ profile: ConnectionProfile | null } | null>(null);
  const [removing, setRemoving] = useState(false);
  const [layout, setLayout] = useState(() => ({ ...defaultLayout, theme: localStorage.getItem('rowquill.theme') === 'light' ? 'light' as const : 'dark' as const }));
  const [searchOpen, setSearchOpen] = useState(false);
  const [searchSeed, setSearchSeed] = useState('');
  const [historyOpen, setHistoryOpen] = useState(false);
  const [catalogEpoch, setCatalogEpoch] = useState(0);
  const [ready, setReady] = useState(!ipc.desktopAvailable);
  const [notice, setNotice] = useState('');
  const [dirtyTables, setDirtyTables] = useState<string[]>([]);
  const [tableRevisions, setTableRevisions] = useState<Record<string, number>>({});
  const [explainConfirm, setExplainConfirm] = useState<{ tab: ConsoleTab; sql: string }>();
  const [details, setDetails] = useState<ObjectRef>();
  const [debuggerPanel, setDebuggerPanel] = useState<{ object: ObjectRef; id: string }>();
  const debuggerWorkspace = useRef<string | undefined>(undefined);
  const [schemaTools, setSchemaTools] = useState<{ mode: SchemaMode; initial?: ObjectRef }>();
  const [dataTools, setDataTools] = useState<{ mode: DataMode; object: ObjectRef }>();
  const [operations, setOperations] = useState<'git' | 'activity' | 'cross-source'>();
  const [gitSelection, setGitSelection] = useState<GitSelection>();
  const [credentialStorage, setCredentialStorage] = useState<CredentialStorage>('session');
  const [ide, setIde] = useState<IdeRequest>();
  const [inspected, setInspected] = useState<{ request: IdeRequest; issues: SqlDiagnostic[] }>();
  const dataToolBusy = useRef(false);
  const [settings, setSettings] = useState(emptySettings);
  const [keymapOpen, setKeymapOpen] = useState(false);
  const [helpOpen, setHelpOpen] = useState(false);
  const [snippetsOpen, setSnippetsOpen] = useState(false);
  const [usages, setUsages] = useState<string>();
  const [paletteHistory, setPaletteHistory] = useState<HistoryItem[]>([]);
  const [highlight, setHighlight] = useState<{ tabId: string; span: StatementSpan }>();
  const tabCounter = useRef(1);
  const sessions = useRef(new Map<string, string>());
  const runs = useRef(new Map<string, ActiveRun>());
  const acknowledgements = useRef(new Map<string, number>());
  const latestSnapshot = useRef<WorkspaceSnapshot | undefined>(undefined);
  const workspaceTimer = useRef<number | undefined>(undefined);
  const canPersist = useRef(true);
  const tableEdits = useRef(new Set<string>());
  const tableWrites = useRef(new Set<string>());
  const sessionTools = useRef(new Set<string>());
  const writeWorkspace = useRef(workspaceWriter(ipc.saveWorkspace));
  const currentSettings = useRef(emptySettings);
  const writeSettings = useRef(workspaceWriter(ipc.saveProductivitySettings));
  const openTabs = useRef(tabs);
  openTabs.current = tabs;
  const tab = tabs.find(item => item.id === activeId) ?? tabs[0];
  const profile = profiles.find(item => item.id === tab.connectionId);
  const engine = engineOf(profile);
  const postgresTools = engine === 'postgres';
  const { theme } = layout;
  const locale = settings.locale ?? 'en-US';
  const strings = localizedStrings(locale);
  const t = (message: string) => localizeMessage(message, locale);
  const setExplorerHidden = (update: (current: boolean) => boolean) => setLayout(current => ({ ...current, explorerHidden: update(current.explorerHidden) }));
  const toggleTheme = () => setLayout(current => ({ ...current, theme: current.theme === 'dark' ? 'light' : 'dark' }));

  useLayoutEffect(() => { document.documentElement.dataset.theme = theme; localStorage.setItem('rowquill.theme', theme); }, [theme]);
  useLayoutEffect(() => { document.documentElement.lang = locale; }, [locale]);

  useEffect(() => {
    if (!ipc.desktopAvailable) return;
    let active = true;
    void ipc.appInfo().then(info => { if (active) setCredentialStorage(info.credentialStorage); }).catch(() => {});
    void ipc.restoreWorkspace().then(snapshot => {
      if (!active) return;
      if (snapshot?.tabs.length) {
        setTabs(snapshot.tabs.map(draft => ({ ...draft, restored: true, result: emptyResult })));
        setActiveId(snapshot.activeId);
        setLayout(normalizeLayout(snapshot.layout));
        tabCounter.current = Math.max(1, ...snapshot.tabs.map(item => Number(/^Console (\d+)$/.exec(item.title)?.[1] ?? 0)));
        latestSnapshot.current = snapshot;
      }
    }).catch(error => { if (active) { canPersist.current = false; setNotice(errorMessage(error)); } })
      .finally(() => { if (active) setReady(true); });
    const listener = ipc.onWindowClose(async event => {
      if (tableWrites.current.size || sessionTools.current.size) { event.preventDefault(); setNotice('Wait for active transactions or SQL tools to finish before closing.'); return; }
      // This effect runs once, so the locale comes from the settings ref rather than the captured t().
      const stopDataTool = dataToolBusy.current;
      if (stopDataTool && !window.confirm(localizeMessage('A data tool is still running. Stop it and close Rowquill?', currentSettings.current.locale ?? 'en-US'))) { event.preventDefault(); return; }
      if (openTabs.current.some(tabHoldsWork) && !window.confirm(localizeMessage('Some consoles have a running query or an open transaction. Close Rowquill and lose uncommitted work?', currentSettings.current.locale ?? 'en-US'))) { event.preventDefault(); return; }
      if (tableEdits.current.size && !window.confirm('Close Rowquill and discard unapplied table changes?')) { event.preventDefault(); return; }
      window.clearTimeout(workspaceTimer.current);
      try {
        // Only after every prompt is accepted, so declining a later one keeps the export running.
        if (stopDataTool) await ipc.cancelTableExport();
        if (debuggerWorkspace.current) {
          try { await ipc.closePlpgsqlDebugger(debuggerWorkspace.current); }
          finally { setDebuggerPanel(undefined); }
        }
        if (canPersist.current && latestSnapshot.current) await writeWorkspace.current(latestSnapshot.current);
        if (currentSettings.current !== emptySettings) await writeSettings.current(currentSettings.current);
      }
      catch (error) { event.preventDefault(); setNotice(errorMessage(error)); }
    });
    void listener.catch(error => { if (active) setNotice(errorMessage(error)); });
    return () => { active = false; window.clearTimeout(workspaceTimer.current); void listener.then(unlisten => unlisten()).catch(() => {}); };
  }, []);

  useEffect(() => {
    if (!ipc.desktopAvailable) return;
    let active = true;
    void ipc.productivitySettings().then(saved => {
      if (active && currentSettings.current === emptySettings) { currentSettings.current = saved; setSettings(saved); }
    }).catch(error => { if (active && !(error instanceof TypeError)) setNotice(errorMessage(error)); });
    return () => { active = false; };
  }, []);

  useLayoutEffect(() => {
    if (!ready || !canPersist.current || !ipc.desktopAvailable) return;
    const snapshot = { activeId: tab.id, tabs: tabs.map(draftOf), layout };
    if (sameWorkspace(latestSnapshot.current, snapshot)) return;
    latestSnapshot.current = snapshot;
    window.clearTimeout(workspaceTimer.current);
    workspaceTimer.current = window.setTimeout(() => void writeWorkspace.current(snapshot).catch(error => setNotice(errorMessage(error))), 350);
  }, [ready, tab.id, tabs, layout]);

  useLayoutEffect(() => {
    for (const item of tabs) {
      if (!item.resultId || item.result.batchSeq === undefined) continue;
      const last = acknowledgements.current.get(item.resultId) ?? -1;
      for (let batch = last + 1; batch <= item.result.batchSeq; batch++) {
        void ipc.ackRows(item.resultId, batch).catch(error => setNotice(errorMessage(error)));
      }
      acknowledgements.current.set(item.resultId, item.result.batchSeq);
    }
  }, [tabs]);

  useEffect(() => {
    if (!ipc.desktopAvailable) return;
    let valid = true;
    void ipc.listProfiles().then(list => { if (valid) setProfiles(list); }).catch(error => { if (valid) setNotice(errorMessage(error)); });
    return () => { valid = false; };
  }, []);

  useEffect(() => {
    if (!ipc.desktopAvailable || !tab.text.trim()) return;
    let valid = true;
    const timer = window.setTimeout(() => {
      void ipc.resolveStatement(tab.text, tab.selection, engine).then(span => { if (valid) setHighlight({ tabId: tab.id, span }); })
        .catch(() => { if (valid) setHighlight(undefined); });
    }, 110);
    return () => { valid = false; window.clearTimeout(timer); };
  }, [tab.id, tab.text, tab.selection, engine]);

  function changeTab(id: string, update: (current: ConsoleTab) => ConsoleTab) {
    setTabs(list => list.map(current => current.id === id ? update(current) : current));
  }

  useEffect(() => {
    if (!ipc.desktopAvailable) return;
    let active = true;
    const timer = window.setInterval(() => {
      for (const [tabId, sessionId] of sessions.current) {
        if (runs.current.has(tabId) || sessionTools.current.has(tabId)) continue;
        void ipc.sessionAlive(sessionId).then(alive => {
          if (!active || alive || sessions.current.get(tabId) !== sessionId || runs.current.has(tabId) || sessionTools.current.has(tabId)) return;
          sessions.current.delete(tabId);
          changeTab(tabId, item => ({ ...item, status: 'disconnected' }));
        }).catch(() => {});
      }
    }, 4000);
    return () => { active = false; window.clearInterval(timer); };
  }, []);

  function updateSettings(update: (previous: ProductivitySettings) => ProductivitySettings) {
    const next = update(currentSettings.current);
    currentSettings.current = next;
    setSettings(next);
    if (ipc.desktopAvailable) void writeSettings.current(next).catch(error => setNotice(errorMessage(error)));
  }

  function createConsole(connectionId = tab.connectionId, name?: string, text?: string, path?: string) {
    const next = { ...newTab(name ?? `Console ${++tabCounter.current}`, connectionId, text), path };
    setTabs(current => [...current, next]);
    setActiveId(next.id);
  }

  function openDebugger(object: ObjectRef) {
    if (debuggerWorkspace.current) return;
    const id = crypto.randomUUID();
    debuggerWorkspace.current = id;
    setDetails(undefined);
    setDebuggerPanel({ object, id });
  }

  function closeDebugger() {
    setDebuggerPanel(undefined);
  }

  useEffect(() => {
    if (debuggerPanel || !debuggerWorkspace.current) return;
    debuggerWorkspace.current = undefined;
    document.querySelector<HTMLElement>('.sql-workspace:not([hidden]) .editor-panel')?.focus();
  }, [debuggerPanel]);

  function forgetSession(id: string) {
    const current = sessions.current.get(id);
    sessions.current.delete(id);
    if (current) void ipc.closeSession(current).catch(error => setNotice(errorMessage(error)));
    changeTab(id, item => ({ ...item, status: undefined }));
  }

  function tabHoldsWork(item: ConsoleTab) {
    return holdsWork(item.status, sessions.current.has(item.id), runs.current.has(item.id));
  }

  function closeTab(closing: ConsoleTab) {
    if (sessionTools.current.has(closing.id)) { setNotice('Wait for the console tool to finish.'); return; }
    if (tableWrites.current.has(closing.id)) { setNotice('Wait for the table transaction to finish.'); return; }
    if (tabHoldsWork(closing) && !window.confirm(t('This console has a running query or an open transaction. Close it and lose uncommitted work?'))) return;
    if (tableEdits.current.has(closing.id) && !window.confirm(`Close ${closing.title} and discard unapplied table changes?`)) return;
    if (closing.text !== closing.savedText && !window.confirm(`Close ${closing.title} and discard unsaved changes?`)) return;
    markTableDirty(closing.id, false);
    if (settings.splitTabId === closing.id || settings.bookmarks.some(mark => mark.tabId === closing.id)) {
      updateSettings(current => ({ ...current, splitTabId: current.splitTabId === closing.id ? null : current.splitTabId, bookmarks: current.bookmarks.filter(mark => mark.tabId !== closing.id) }));
    }
    const run = runs.current.get(closing.id);
    if (run) run.closed = true;
    runs.current.delete(closing.id);
    if (closing.resultId) acknowledgements.current.delete(closing.resultId);
    if (ipc.desktopAvailable) void ipc.releaseResult(closing.id).catch(error => setNotice(errorMessage(error)));
    forgetSession(closing.id);
    const next = tabs.filter(item => item.id !== closing.id);
    if (!next.length) next.push(newTab(`Console ${++tabCounter.current}`, closing.connectionId));
    if (tab.id === closing.id) setActiveId(next[Math.min(tabs.indexOf(closing), next.length - 1)].id);
    setTabs(next);
  }

  function assignConnection(connectionId: string) {
    if (connectionId === tab.connectionId || tab.preview || tab.table || runs.current.has(tab.id) || sessionTools.current.has(tab.id)) return;
    if (tabHoldsWork(tab) && !window.confirm(t('Changing the connection closes this session. Lose uncommitted work?'))) return;
    forgetSession(tab.id);
    if (tab.resultId) acknowledgements.current.delete(tab.resultId);
    changeTab(tab.id, item => ({ ...item, connectionId, result: emptyResult, resultId: undefined, resultSource: undefined, issue: undefined, plan: undefined }));
  }

  async function runStatement(requested = tab, mode: QueryMode = 'statement') {
    const profile = profiles.find(item => item.id === requested.connectionId);
    if (!ipc.desktopAvailable || !profile || requested.table || !requested.text.trim() || runs.current.has(requested.id) || sessionTools.current.has(requested.id)) return;
    const context: ActiveRun = { id: crypto.randomUUID(), started: false, cancelled: false };
    const snapshot = { ...requested };
    const source = `${profile.label} / ${profile.database}`;
    if (snapshot.resultId) acknowledgements.current.delete(snapshot.resultId);
    runs.current.set(snapshot.id, context);
    changeTab(snapshot.id, item => ({ ...item, result: { ...emptyResult, status: 'running' }, resultId: context.id, resultSource: source, issue: undefined, plan: undefined }));

    function handle(event: QueryEvent, span: StatementSpan) {
      if (event.runId !== context.id || runs.current.get(snapshot.id) !== context) return;
      if (event.type === 'finished') {
        runs.current.delete(snapshot.id);
        if (event.sessionClosed) sessions.current.delete(snapshot.id);
      }
      changeTab(snapshot.id, item => {
        if (item.resultId !== event.runId) return item;
        const result = updateResult(item.result, event);
        const offset = event.type === 'finished' ? event.error?.sqlPosition : undefined;
        return { ...item, result, status: event.type === 'finished' ? event.sessionStatus ?? (event.sessionClosed ? 'disconnected' : 'idle') : item.status, issue: offset !== undefined && snapshot.text === item.text
          ? { offset: span.startUtf16 + offset, message: result.error!.message } : item.issue };
      });
    }

    function abandoned() { return runs.current.get(snapshot.id) !== context || context.cancelled; }
    try {
      const span = mode === 'script' ? { startUtf16: 0, endUtf16: snapshot.text.length } : await ipc.resolveStatement(snapshot.text, snapshot.selection, engineOf(profile));
      if (abandoned()) return;
      let session = sessions.current.get(snapshot.id);
      if (!session) {
        session = await ipc.openSession(profile.id, snapshot.preview);
        if (abandoned()) { await ipc.closeSession(session); return; }
        sessions.current.set(snapshot.id, session);
      }
      context.started = true;
      await ipc.startQuery(session, context.id, snapshot.id, snapshot.text.slice(span.startUtf16, span.endUtf16), event => handle(event, span), mode);
      if (context.closed) { await ipc.releaseResult(snapshot.id); return; }
      if (context.cancelled && runs.current.get(snapshot.id) === context) await ipc.cancelQuery(context.id);
    } catch (error) {
      if (runs.current.get(snapshot.id) !== context) return;
      runs.current.delete(snapshot.id);
      const issue: AppError = error && typeof error === 'object' && 'code' in error ? error as AppError : { code: 'query', message: errorMessage(error), retryable: true };
      if (issue.code === 'session_closed') sessions.current.delete(snapshot.id);
      changeTab(snapshot.id, item => ({ ...item, result: { ...emptyResult, status: 'failed', error: issue } }));
    } finally {
      if (context.cancelled && !context.started && runs.current.get(snapshot.id) === context) {
        runs.current.delete(snapshot.id);
        changeTab(snapshot.id, item => ({ ...item, result: { ...emptyResult, status: 'cancelled' } }));
      }
    }
  }

  async function consoleTool(requested: ConsoleTab, useSession: (sessionId: string) => Promise<void>, openIfMissing = true) {
    if (!requested.connectionId || runs.current.has(requested.id) || sessionTools.current.has(requested.id)) return;
    sessionTools.current.add(requested.id);
    changeTab(requested.id, item => ({ ...item, runningTool: true }));
    setNotice('');
    try {
      let sessionId = sessions.current.get(requested.id);
      if (!sessionId) {
        if (!openIfMissing) { setNotice(t('This transaction session is no longer available.')); return; }
        sessionId = await ipc.openSession(requested.connectionId, requested.preview);
        sessions.current.set(requested.id, sessionId);
      }
      await useSession(sessionId);
    } catch (error) {
      if (error && typeof error === 'object' && 'code' in error && ['session_closed', 'explain_timeout', 'explain_connection'].includes(String(error.code))) {
        forgetSession(requested.id);
        changeTab(requested.id, item => ({ ...item, status: 'disconnected' }));
      }
      setNotice(errorMessage(error));
    } finally {
      sessionTools.current.delete(requested.id);
      changeTab(requested.id, item => ({ ...item, runningTool: false }));
    }
  }

  async function transaction(action: TransactionAction) {
    const requested = tab;
    if (action !== 'begin' && !sessions.current.has(requested.id)) { setNotice(t('This transaction session is no longer available.')); return; }
    let confirmed = false;
    if (action === 'commit' && requested.status === 'unknown') {
      if (!window.confirm(t('The transaction state could not be verified. Send COMMIT to PostgreSQL?'))) return;
      confirmed = true;
    }
    await consoleTool(requested, async sessionId => {
      let outcome;
      try { outcome = await ipc.transactionAction(sessionId, action, confirmed); }
      catch (error) {
        if (action !== 'commit' || !(error && typeof error === 'object' && 'code' in error && error.code === 'transaction_unknown')) throw error;
        changeTab(requested.id, item => ({ ...item, status: 'unknown' }));
        if (!window.confirm(t('The transaction state could not be verified. Send COMMIT to PostgreSQL?'))) return;
        outcome = await ipc.transactionAction(sessionId, action, true);
      }
      if (outcome.sessionClosed) sessions.current.delete(requested.id);
      changeTab(requested.id, item => ({ ...item, status: outcome.status }));
      if (outcome.error) setNotice(errorMessage(outcome.error));
    }, action === 'begin');
  }

  function executeExplain(requested: ConsoleTab, sql: string, mode: ExplainMode, confirmed = false) {
    void consoleTool(requested, async sessionId => {
      try {
        const plan = await ipc.explainQuery(sessionId, sql, mode, confirmed);
        changeTab(requested.id, item => ({ ...item, plan, status: plan.sessionStatus }));
      } catch (error) {
        const status = await ipc.transactionStatus(sessionId).catch(() => 'unknown' as const);
        if (status === 'disconnected') sessions.current.delete(requested.id);
        changeTab(requested.id, item => ({ ...item, status }));
        throw error;
      }
    });
  }

  async function prepareExplain(mode: ExplainMode) {
    try {
      const requested = tab;
      const span = await ipc.resolveStatement(requested.text, requested.selection);
      const sql = requested.text.slice(span.startUtf16, span.endUtf16);
      if (mode === 'analyze') setExplainConfirm({ tab: requested, sql });
      else executeExplain(requested, sql, mode);
    } catch (error) { setNotice(errorMessage(error)); }
  }

  async function openPreview(object: ObjectRef) {
    try {
      const sql = await ipc.previewObject(object);
      const next = { ...newTab(object.name, object.connectionId, sql), preview: true };
      setTabs(items => [...items, next]);
      setActiveId(next.id);
      await runStatement(next);
    } catch (error) { setNotice(errorMessage(error)); }
  }

  function openTable(object: ObjectRef) {
    const previous = tabs.find(item => item.table?.connectionId === object.connectionId && item.table.schema === object.schema && item.table.name === object.name);
    if (previous) { setActiveId(previous.id); return; }
    const next = { ...newTab(object.name, object.connectionId), table: object };
    setTabs(items => [...items, next]);
    setActiveId(next.id);
  }

  function openObjectDraft(object: ObjectRef, count: boolean) {
    const source = profiles.find(item => item.id === object.connectionId);
    createConsole(object.connectionId, `${count ? 'Count' : 'Select'} ${object.name}`, `SELECT ${count ? 'count(*)' : '*'}\nFROM ${qualifiedName(object, engineOf(source))};`);
  }

  function selectedSql(item: ConsoleTab) {
    const { anchorUtf16, focusUtf16 } = item.selection;
    return item.text.slice(Math.min(anchorUtf16, focusUtf16), Math.max(anchorUtf16, focusUtf16));
  }

  async function formatDocument() {
    const requested = tab;
    try {
      const formatted = await ipc.formatSql(requested.text);
      changeTab(requested.id, item => item.text === requested.text ? { ...item, text: formatted, issue: undefined } : item);
    } catch (error) { setNotice(errorMessage(error)); }
  }

  function openIde(mode: IdeRequest['mode']) {
    setIde({ mode, tabId: tab.id, text: tab.text, cursor: tab.selection.focusUtf16, connectionId: profile?.id, engine });
  }

  function applyIdeEdits(request: IdeRequest, edits: SqlEdit[]) {
    if (!edits.length || tab.id !== request.tabId || tab.text !== request.text || profile?.id !== request.connectionId || tab.table || tab.preview) return false;
    const text = applySqlEdits(request.text, edits);
    if (text === undefined) return false;
    const offset = edits[0].startUtf16;
    changeTab(tab.id, item => item.text === request.text ? { ...item, text, restored: false, issue: undefined, selection: { anchorUtf16: offset, focusUtf16: offset } } : item);
    setIde(undefined);
    window.requestAnimationFrame(() => document.querySelector<HTMLElement>('.split-primary .monaco-editor textarea')?.focus());
    return true;
  }

  function bookmark() {
    const point = tab.selection.focusUtf16;
    const line = tab.text.slice(0, point).split('\n').length;
    const mark = { tabId: tab.id, label: `${tab.title} · Line ${line}`, selection: { ...tab.selection } };
    updateSettings(current => ({ ...current, bookmarks: [...current.bookmarks.filter(item => item.tabId !== mark.tabId || item.selection.focusUtf16 !== point), mark].slice(-200) }));
    setNotice(`Bookmarked ${mark.label}`);
  }

  function jump(target: Bookmark) {
    if (!tabs.some(item => item.id === target.tabId)) return;
    changeTab(target.tabId, item => ({ ...item, selection: target.selection, issue: undefined }));
    setActiveId(target.tabId);
    setSnippetsOpen(false); setUsages(undefined);
    window.requestAnimationFrame(() => document.querySelector<HTMLElement>('.split-primary .monaco-editor textarea')?.focus());
  }

  function toggleSplit() {
    if (settings.splitTabId) { updateSettings(current => ({ ...current, splitTabId: null })); return; }
    const other = [...tabs].reverse().find(item => !item.table && item.id !== tab.id);
    if (other) { updateSettings(current => ({ ...current, splitTabId: other.id })); return; }
    const next = newTab(`Console ${++tabCounter.current}`, tab.connectionId);
    setTabs(items => [...items, next]);
    updateSettings(current => ({ ...current, splitTabId: next.id }));
  }

  function tokenAtCaret() {
    const selected = selectedSql(tab).trim();
    const caret = tab.selection.focusUtf16;
    const before = tab.text.slice(0, caret).match(/[\p{L}\p{N}_$]+$/u)?.[0] ?? '';
    const after = tab.text.slice(caret).match(/^[\p{L}\p{N}_$]+/u)?.[0] ?? '';
    return selected || before + after;
  }

  function markTableDirty(id: string, dirty: boolean) {
    if (dirty === tableEdits.current.has(id)) return;
    if (dirty) tableEdits.current.add(id); else tableEdits.current.delete(id);
    setDirtyTables([...tableEdits.current]);
  }

  function cancelStatement() {
    const context = runs.current.get(tab.id);
    if (!context || context.cancelled) return;
    context.cancelled = true;
    changeTab(tab.id, item => ({ ...item, result: { ...item.result, status: 'cancelling' } }));
    if (context.started) void ipc.cancelQuery(context.id).catch(error => setNotice(errorMessage(error)));
  }

  async function openFile() {
    try { const file = await ipc.openSqlFile(); if (file) createConsole(tab.connectionId, file.name, file.text, file.path); }
    catch (error) { setNotice(errorMessage(error)); }
  }

  function openGitFile(file: SqlFile) {
    const comparable = (path: string | null | undefined) => credentialStorage === 'windows'
      ? path?.replaceAll('\\', '/').replace(/^\/\/\?\//, '').toLowerCase() : path;
    const existing = tabs.find(item => !item.preview && !item.table && comparable(item.path) === comparable(file.path));
    setOperations(undefined);
    if (existing) setActiveId(existing.id);
    else createConsole(tab.connectionId, file.name, file.text, file.path);
    window.requestAnimationFrame(() => document.querySelector<HTMLElement>('.split-primary .monaco-editor textarea')?.focus());
  }

  async function saveFile() {
    const text = tab.text;
    try {
      const file = await ipc.saveSqlFile(tab.title.endsWith('.sql') ? tab.title : `${tab.title}.sql`, exportSqlText(text, tab.eol));
      if (file) changeTab(tab.id, item => ({ ...item, title: file.name, path: file.path, savedText: text, restored: false }));
    } catch (error) { setNotice(errorMessage(error)); }
  }

  async function saveConnection(connection: ConnectionProfile, credential: Parameters<typeof ipc.saveProfile>[1], sshCredential?: Parameters<typeof ipc.saveProfile>[2], entraReceipt?: string) {
    const previous = form?.profile;
    const reconnect = previous && (connectionRequiresReconnect(previous, connection) || credential.kind !== 'keep' || (sshCredential && sshCredential.kind !== 'keep') || !!entraReceipt);
    if (reconnect && tabs.some(item => item.connectionId === connection.id && (runs.current.has(item.id) || sessionTools.current.has(item.id) || tableWrites.current.has(item.id)))) {
      throw new Error('Wait for queries on this connection to finish before changing its connection settings.');
    }
    if (reconnect && tabs.some(item => item.connectionId === connection.id && tableEdits.current.has(item.id))) {
      throw new Error('Apply or discard the pending table edits before changing this connection.');
    }
    if (reconnect) await requireClosedTransactions(connection.id);
    const saved = await ipc.saveProfile(connection, credential, sshCredential, entraReceipt);
    if (previous) setCatalogEpoch(epoch => epoch + 1);
    if (reconnect) {
      tabs.filter(item => item.connectionId === saved.id).forEach(item => forgetSession(item.id));
      setTableRevisions(current => ({ ...current, [saved.id]: (current[saved.id] ?? 0) + 1 }));
    }
    setProfiles(current => [...current.filter(item => item.id !== saved.id), saved].sort((a, b) => a.label.localeCompare(b.label)));
    setForm(null);
    if (!form?.profile) {
      if (runs.current.has(tab.id)) createConsole(saved.id);
      else if (tab.preview || tab.table) createConsole(saved.id);
      else assignConnection(saved.id);
    }
  }

  async function requireClosedTransactions(connectionId: string) {
    const active = tabs.filter(item => item.connectionId === connectionId).flatMap(item => {
      const session = sessions.current.get(item.id);
      return session ? [session] : [];
    });
    const statuses = await Promise.all(active.map(ipc.transactionStatus));
    const open = statuses.some(status => status === 'inTransaction' || status === 'failedTransaction');
    if (open || statuses.includes('unknown') && !window.confirm(t('The transaction state could not be verified. Continue and lose uncommitted work?'))) {
      throw new Error(t('Commit or roll back open transactions before changing this connection.'));
    }
  }

  async function forgetEnterpriseSignIn(connectionId: string) {
    if (tabs.some(item => item.connectionId === connectionId && (runs.current.has(item.id) || sessionTools.current.has(item.id) || tableWrites.current.has(item.id)))) {
      throw new Error('Wait for queries on this connection to finish before clearing its sign-in.');
    }
    await requireClosedTransactions(connectionId);
    await ipc.forgetEntraSignIn(connectionId);
    tabs.filter(item => item.connectionId === connectionId).forEach(item => forgetSession(item.id));
    setCatalogEpoch(epoch => epoch + 1);
  }

  // The Explorer menu is not modal: without this, work started during the awaits would be closed unasked.
  async function removeConnection(connectionId: string) {
    setRemoving(true);
    try { await removeIdleConnection(connectionId); } finally { setRemoving(false); }
  }

  async function removeIdleConnection(connectionId: string) {
    const affected = tabs.filter(item => item.connectionId === connectionId);
    if (affected.some(item => runs.current.has(item.id) || sessionTools.current.has(item.id) || tableWrites.current.has(item.id))) {
      throw new Error(t('Wait for queries on this connection to finish before removing it.'));
    }
    if (affected.some(item => tableEdits.current.has(item.id))) {
      throw new Error(t('Apply or discard pending table edits before removing this connection.'));
    }
    await requireClosedTransactions(connectionId);
    await ipc.removeConnection(connectionId);
    // Queries on other connections keep updating tabs while we wait.
    const latest = openTabs.current;
    const connected = latest.filter(item => item.connectionId === connectionId);
    const closed = new Set(connected.filter(item => item.table || item.preview).map(item => item.id));
    connected.forEach(item => forgetSession(item.id));
    for (const id of closed) void ipc.releaseResult(id).catch(error => setNotice(errorMessage(error)));
    const next = latest.filter(item => !closed.has(item.id)).map(item =>
      item.connectionId === connectionId ? { ...item, connectionId: '', status: undefined } : item);
    if (!next.length) next.push(newTab(`Console ${++tabCounter.current}`, ''));
    if (closed.has(tab.id)) setActiveId(next[0].id);
    setTabs(next);
    if (closed.size) updateSettings(current => ({ ...current, splitTabId: closed.has(current.splitTabId ?? '') ? null : current.splitTabId,
      bookmarks: current.bookmarks.filter(bookmark => !closed.has(bookmark.tabId)) }));
    setProfiles(current => current.filter(item => item.id !== connectionId));
    setCatalogEpoch(epoch => epoch + 1);
    setForm(null);
    // The focused row is gone, so hand the keyboard back to the tree.
    window.requestAnimationFrame(() => document.querySelector<HTMLElement>('.database-tree [role="treeitem"][tabindex="0"]')?.focus());
  }

  const busy = tab.result.status === 'running' || tab.result.status === 'cancelling' || !!tab.runningTool;
  const runReason = tab.table ? 'Open a SQL console to run a statement.' : !ipc.desktopAvailable ? 'Available in the Rowquill desktop app.' : !profile ? strings.connectFirst
    : busy ? strings.runInProgress : !tab.text.trim() ? strings.statementFirst : '';
  const postgresOnly = t('This SQL tool is available for PostgreSQL connections.');
  const canInspect = ipc.desktopAvailable && !tab.table && !tab.preview && !!tab.text.trim();
  const canInspectActivity = ipc.desktopAvailable && profiles.some(item => engineOf(item) !== 'sqlite');
  const diagnostics = inspected?.request.tabId === tab.id && inspected.request.text === tab.text
    && inspected.request.connectionId === profile?.id && inspected.request.engine === engine ? inspected.issues : undefined;
  const actions = new ActionRegistry(settings.keymap);
  actions.register({ id: 'run', labelKey: 'run', shortcut: 'Mod+Enter', isEnabled: () => !runReason, disabledReason: () => runReason, run: () => void runStatement() });
  actions.register({ id: 'run-script', labelKey: 'runScript', shortcut: 'Mod+Shift+Enter', isEnabled: () => postgresTools && !runReason && !tab.preview, disabledReason: () => !postgresTools ? postgresOnly : runReason || 'Open a regular SQL console to run a script.', run: () => void runStatement(tab, 'script') });
  actions.register({ id: 'explain', labelKey: 'explain', isEnabled: () => postgresTools && !runReason, disabledReason: () => !postgresTools ? postgresOnly : runReason, run: () => void prepareExplain('plan') });
  actions.register({ id: 'analyze', labelKey: 'analyze', isEnabled: () => postgresTools && !runReason && !tab.preview, disabledReason: () => !postgresTools ? postgresOnly : runReason, run: () => void prepareExplain('analyze') });
  actions.register({ id: 'stop', labelKey: 'stop', shortcut: 'Mod+Shift+F2', isEnabled: () => tab.result.status === 'running', disabledReason: () => strings.noRun, run: cancelStatement });
  actions.register({ id: 'console', labelKey: 'newConsole', shortcut: 'Mod+T', isEnabled: () => true, run: () => createConsole() });
  actions.register({ id: 'connection', labelKey: 'newConnection', shortcut: 'Mod+Shift+N', isEnabled: () => ipc.desktopAvailable, run: () => setForm({ profile: null }) });
  actions.register({ id: 'open', labelKey: 'openFile', shortcut: 'Mod+O', isEnabled: () => ipc.desktopAvailable, run: () => void openFile() });
  actions.register({ id: 'save', labelKey: 'saveFile', shortcut: 'Mod+S', isEnabled: () => ipc.desktopAvailable && !tab.table, run: () => void saveFile() });
  actions.register({ id: 'theme', labelKey: 'toggleTheme', isEnabled: () => true, run: toggleTheme });
  actions.register({ id: 'explorer', labelKey: 'toggleExplorer', shortcut: 'Mod+B', isEnabled: () => true, run: () => setExplorerHidden(current => !current) });
  actions.register({ id: 'find-object', labelKey: 'findObject', shortcut: 'Mod+P', isEnabled: () => profiles.length > 0, run: () => { setExplorerHidden(() => false); setSearchSeed(''); setSearchOpen(true); } });
  actions.register({ id: 'schema-tools', labelKey: 'schemaTools', isEnabled: () => profiles.length > 0, run: () => setSchemaTools({ mode: 'diagram' }) });
  actions.register({ id: 'compare-schemas', labelKey: 'compareSchemas', isEnabled: () => profiles.length > 0, run: () => setSchemaTools({ mode: 'compare' }) });
  actions.register({ id: 'git-workspace', labelKey: 'gitWorkspace', shortcut: 'Mod+Alt+G', isEnabled: () => ipc.desktopAvailable, run: () => setOperations('git') });
  actions.register({ id: 'server-activity', labelKey: 'serverActivity', shortcut: 'Mod+Alt+A', isEnabled: () => canInspectActivity, disabledReason: () => 'Choose PostgreSQL or MySQL to inspect server sessions.', run: () => setOperations('activity') });
  actions.register({ id: 'cross-source', labelKey: 'crossSource', shortcut: 'Mod+Alt+J', isEnabled: () => ipc.desktopAvailable && profiles.length >= 2, disabledReason: () => t('Add two connections to join data across sources.'), run: () => setOperations('cross-source') });
  actions.register({ id: 'history', labelKey: 'history', shortcut: isMac() ? 'Mod+Shift+H' : 'Mod+Alt+H', isEnabled: () => ipc.desktopAvailable, run: () => setHistoryOpen(true) });
  actions.register({ id: 'format', labelKey: 'format', shortcut: 'Mod+Alt+L', isEnabled: () => postgresTools && ipc.desktopAvailable && !tab.table && !tab.preview && !!tab.text.trim(), disabledReason: () => !postgresTools ? postgresOnly : '', run: () => void formatDocument() });
  actions.register({ id: 'inspect-sql', labelKey: 'inspectSql', shortcut: 'Alt+Enter', isEnabled: () => canInspect, run: () => openIde('inspect') });
  actions.register({ id: 'rename-sql', labelKey: 'renameSql', shortcut: 'Mod+Alt+R', isEnabled: () => canInspect && postgresTools, disabledReason: () => !postgresTools ? postgresOnly : '', run: () => openIde('rename') });
  actions.register({ id: 'snippets', labelKey: 'snippets', isEnabled: () => true, run: () => setSnippetsOpen(true) });
  actions.register({ id: 'bookmark', labelKey: 'bookmark', shortcut: 'Mod+Alt+B', isEnabled: () => !tab.table, run: bookmark });
  actions.register({ id: 'usages', labelKey: 'usages', shortcut: 'Mod+Shift+F', isEnabled: () => !tab.table, run: () => setUsages(tokenAtCaret()) });
  actions.register({ id: 'jump-object', labelKey: 'jumpObject', shortcut: 'F12', isEnabled: () => !!profile && !tab.table, run: () => { setExplorerHidden(() => false); setSearchSeed(tokenAtCaret().replaceAll('"', '')); setSearchOpen(true); } });
  actions.register({ id: 'keymap', labelKey: 'keymap', isEnabled: () => true, run: () => setKeymapOpen(true) });
  actions.register({ id: 'help', labelKey: 'help', shortcut: 'F1', isEnabled: () => true, run: () => setHelpOpen(true) });
  actions.register({ id: 'split', labelKey: 'split', isEnabled: () => !tab.table, run: toggleSplit });
  const keymapActions = actions.list().map(action => ({ ...action, shortcut: action.defaultShortcut }));
  const shortcut = (id: string) => shortcutLabel(actions.shortcutFor(id));
  for (const item of settings.snippets) actions.register({ id: `snippet-${item.id}`, labelKey: 'snippets', label: `Snippet · ${item.title}`, keywords: item.sql, isEnabled: () => true, run: () => createConsole(tab.connectionId, item.title, item.sql) });
  for (const item of paletteHistory) actions.register({ id: `history-${item.id}`, labelKey: 'history', label: `History · ${item.sql.trim().replace(/\s+/g, ' ').slice(0, 85)}`, keywords: `${item.connectionLabel} ${item.sql}`, isEnabled: () => true, run: () => openHistory(item) });

  function openHistory(item: HistoryItem) {
    const connectionId = profiles.some(profile => profile.id === item.connectionId) ? item.connectionId : '';
    const draft = { ...newTab(`Console ${++tabCounter.current}`, connectionId, item.sql), savedText: '' };
    setTabs(current => [...current, draft]);
    setActiveId(draft.id);
    setHistoryOpen(false);
  }

  const split = settings.splitTabId && tabs.find(item => item.id === settings.splitTabId && item.id !== tab.id && !item.table);
  const usageMatches = usages?.trim() ? tabs.flatMap(item => {
    const matcher = new RegExp(usages.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'), 'giu');
    const matches: Bookmark[] = [];
    for (const match of item.text.matchAll(matcher)) {
      matches.push({ tabId: item.id, label: `${item.title} · Line ${item.text.slice(0, match.index).split('\n').length}`, selection: { anchorUtf16: match.index, focusUtf16: match.index + match[0].length } });
      if (matches.length === 20) break;
    }
    return matches;
  }) : [];

  if (!ready) return <div className="workspace-loading" role="status">{t('Opening Rowquill workspace…')}</div>;
  return <LocaleContext.Provider value={locale}>
    <WorkspaceShell activeTabId={tab.id} actions={actions} explorerHidden={layout.explorerHidden} layout={layout} onLayout={dimensions => setLayout(current => ({ ...current, ...dimensions }))}
      onPalette={() => { if (ipc.desktopAvailable) void ipc.listHistory(undefined, undefined).then(page => setPaletteHistory(page.items)).catch(() => {}); }}
      context={<span className="context-label" title={profile ? engine === 'sqlite' ? profile.sqlitePath : `${profile.host}:${profile.port}` : undefined}><span className={`connection-dot ${profile?.environment ?? 'unassigned'}`} />{profile ? t(environmentLabels[profile.environment]) : t('No connection')}{profile?.ssh && <small>SSH</small>}</span>}
      controls={<>
        <details className="sql-tools-menu operations-menu"><summary aria-label={t('Operations')} title={t('Operations')}><Activity size={16} /></summary>
          <div className="sql-tools-popover">{actions.list().filter(action => ['git-workspace', 'server-activity', 'cross-source'].includes(action.id)).map(action =>
            <button key={action.id} disabled={!action.isEnabled()} onClick={event => {
              const menu = event.currentTarget.closest('details');
              menu?.querySelector('summary')?.focus();
              menu?.removeAttribute('open');
              action.run();
            }}>{strings[action.labelKey]} {action.shortcut && <kbd>{shortcutLabel(action.shortcut)}</kbd>}</button>)}</div>
        </details>
        <button className="icon-button" disabled={!profiles.length} onClick={() => setSchemaTools({ mode: 'diagram' })} aria-label={strings.schemaTools} title={strings.schemaTools}><Workflow size={16} /></button><select className="locale-picker" aria-label={t('Interface language')} value={locale} onChange={event => updateSettings(current => ({ ...current, locale: event.target.value as Locale }))}><option value="en-US">English</option><option value="vi-VN">Tiếng Việt</option></select><button className="icon-button" disabled={!ipc.desktopAvailable} onClick={() => setHistoryOpen(true)} aria-label={strings.history} title={`${strings.history} (${shortcut('history')})`}><Clock3 size={16} /></button><button className="icon-button" onClick={() => setExplorerHidden(current => !current)} aria-label={strings.toggleExplorer} title={`${strings.toggleExplorer} (${shortcut('explorer')})`}><PanelLeft size={16} /></button><button className="icon-button" onClick={toggleTheme} aria-label={strings.toggleTheme} title={strings.toggleTheme}>{theme === 'dark' ? <Sun size={16} /> : <Moon size={16} />}</button><button className="icon-button" onClick={() => setHelpOpen(true)} aria-label={strings.help} title={`${strings.help} (${shortcut('help')})`}><CircleHelp size={16} /></button></>}
      explorer={<Explorer key={catalogEpoch} profiles={profiles} activeId={profile?.id} searchOpen={searchOpen} initialSearch={searchSeed} searchShortcut={shortcut('find-object')}
        onCloseSearch={() => setSearchOpen(false)} onOpenSearch={() => { setSearchSeed(''); setSearchOpen(true); }} onAdd={() => setForm({ profile: null })}
        onActivate={assignConnection} onEdit={item => setForm({ profile: item })}
        onRemove={item => { if (window.confirm(t(removeConfirmation))) void removeConnection(item.id).catch(error => setNotice(errorMessage(error))); }}
        onPreview={object => void openPreview(object)} onBrowse={openTable} onDetails={setDetails} onDraft={openObjectDraft} onDebug={ipc.desktopAvailable ? openDebugger : undefined}
        onSchemaTools={(mode, initial) => setSchemaTools({ mode, initial })} onDataTools={(mode, object) => setDataTools({ mode, object })} />}
      tabs={<div className="tabbar"><div role="tablist" aria-label="SQL consoles" className="console-tabs" onKeyDown={event => {
        if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return;
        const index = tabs.findIndex(item => item.id === tab.id);
        const next = tabs[(index + (event.key === 'ArrowLeft' ? -1 : 1) + tabs.length) % tabs.length];
        event.preventDefault(); setActiveId(next.id); document.getElementById(`tab-${next.id}`)?.focus();
      }}>{tabs.map(item => <div className={`tab-container${item.id === tab.id ? ' active' : ''}`} key={item.id}>
        <button type="button" role="tab" tabIndex={item.id === tab.id ? 0 : -1} aria-selected={item.id === tab.id} id={`tab-${item.id}`} onClick={() => setActiveId(item.id)} title={item.path || item.title}>{item.table ? <Table2 size={15} /> : <FileCode2 size={15} />}<span>{item.title}</span>{(item.text !== item.savedText || dirtyTables.includes(item.id)) && <span className="dirty-dot" aria-label="Unsaved changes" />}{item.restored && <Clock3 className="restored-tab" size={12} aria-label="Restored tab" />}</button>
        <button className="icon-button close-tab" aria-label={`Close ${item.title}`} title={`Close ${item.title}`} onClick={() => closeTab(item)}><X size={13} /></button>
      </div>)}</div><button className="icon-button add-tab" aria-label={strings.newConsole} title={`${strings.newConsole} (${shortcut('console')})`} onClick={() => createConsole()}><Plus size={16} /></button></div>}
      toolbar={<>{!tab.table && <div className="runbar"><button className="primary-button" title={runReason || `${strings.run} (${shortcut('run')})`} disabled={!!runReason} onClick={() => void runStatement()}><Play size={14} fill="currentColor" />{t('Run')} <kbd>{shortcut('run')}</kbd></button><button className="icon-button stop-button" aria-label={strings.stop} title={`${strings.stop} (${shortcut('stop')})`} disabled={tab.result.status !== 'running'} onClick={cancelStatement}><Square size={14} /></button>
        <div className="run-divider" /><Database size={15} className="toolbar-db" /><select className="profile-select" aria-label={t('Console connection')} value={tab.connectionId} disabled={busy || !profiles.length || tab.preview} onChange={event => assignConnection(event.target.value)}><option value="">{t('Select connection')}</option>{profiles.map(item => <option key={item.id} value={item.id}>{item.label} / {item.database}</option>)}</select>{tab.preview && <span className="preview-label">{t('Read-only preview')}</span>}
        {postgresTools && !tab.preview && <TransactionControls status={tab.status ?? 'disconnected'} hasSession={sessions.current.has(tab.id)} disabled={!profile || busy} onAction={action => void transaction(action)} />}
        <details className="sql-tools-menu"><summary>{t('SQL tools')}</summary><div className="sql-tools-popover">
          {postgresTools && <><button disabled={!!runReason || tab.preview} onClick={() => void runStatement(tab, 'script')}>{t('Run entire script')} <kbd>{shortcut('run-script')}</kbd></button><button disabled={!!runReason} onClick={() => void prepareExplain('plan')}>{t('Explain')}</button><button disabled={!!runReason || tab.preview} onClick={() => void prepareExplain('analyze')}>{t('Explain analyze…')}</button></>}
          <button disabled={!canInspect} onClick={event => { event.currentTarget.closest('details')?.removeAttribute('open'); openIde('inspect'); }}>{strings.inspectSql} <kbd>{(settings.keymap['inspect-sql'] ?? 'Alt+Enter').replaceAll('+', ' ')}</kbd></button>
          {postgresTools && <button disabled={!canInspect} onClick={event => { event.currentTarget.closest('details')?.removeAttribute('open'); openIde('rename'); }}>{strings.renameSql} <kbd>{shortcut('rename-sql')}</kbd></button>}
        </div></details><div className="run-spacer" />
        <button className="icon-button" disabled={!ipc.desktopAvailable} aria-label={strings.openFile} title={`${strings.openFile} (${shortcut('open')})`} onClick={() => void openFile()}><FolderOpen size={17} /></button><button className="icon-button" disabled={!ipc.desktopAvailable} aria-label={strings.saveFile} title={`${strings.saveFile} (${shortcut('save')})`} onClick={() => void saveFile()}><Save size={16} /></button></div>}
        {notice && <div className="workspace-notice" role="alert"><CircleAlert size={15} />{notice}<button className="icon-button" aria-label="Dismiss notice" onClick={() => setNotice('')}><X size={14} /></button></div>}</>}
      editor={<Suspense fallback={<div className="editor-loading">Loading SQL editor…</div>}><SplitWorkspace primary={<SqlEditor tabId={tab.id} tabIds={tabs.map(item => item.id)} text={tab.text} theme={theme} language={engine === 'mysql' ? 'mysql' : 'sql'} engine={engine} connectionId={profile?.id} readOnly={tab.preview} diagnostics={diagnostics}
        span={highlight?.tabId === tab.id ? highlight.span : undefined} issue={tab.issue} selection={tab.selection}
        onEdit={(id, text) => changeTab(id, item => ({ ...item, text, issue: undefined, restored: false }))}
        onSelection={(id, selection) => changeTab(id, item => ({ ...item, selection }))} />} companion={split ? {
          title: split.title, activate: () => { updateSettings(current => ({ ...current, splitTabId: tab.id })); setActiveId(split.id); },
          close: () => updateSettings(current => ({ ...current, splitTabId: null })),
          editor: <SqlEditor tabId={split.id} tabIds={[split.id]} text={split.text} theme={theme} language={engineOf(profiles.find(item => item.id === split.connectionId)) === 'mysql' ? 'mysql' : 'sql'} selection={split.selection} readOnly onEdit={() => {}} onSelection={() => {}} />,
        } : undefined} /></Suspense>}
      results={<ResultsPreview key={`${tab.id}:${tab.resultId ?? ''}`} result={tab.result} runShortcut={shortcut('run')} source={tab.resultSource} runId={tab.resultId} plan={tab.plan} density={layout.density} onDensity={density => setLayout(current => ({ ...current, density }))} />}
      dataActive={!!tab.table} dataTabs={tabs.filter(item => item.table).map(item => <div key={`${item.id}:${tableRevisions[item.connectionId] ?? 0}`} className="data-tab-panel" tabIndex={-1} hidden={item.id !== tab.id} onFocus={event => {
        if (event.target === event.currentTarget) event.currentTarget.querySelector<HTMLElement>('[role="grid"]')?.focus();
      }}><TableTab object={item.table!} density={layout.density} onDensity={density => setLayout(current => ({ ...current, density }))} locked={profiles.find(value => value.id === item.connectionId)?.gridReadOnly}
        onDirty={dirty => markTableDirty(item.id, dirty)} onApplying={pending => { if (pending) tableWrites.current.add(item.id); else tableWrites.current.delete(item.id); }} /></div>)}
      status={<><span><span className={`connection-dot ${sessions.current.has(tab.id) ? 'local' : 'unassigned'}`} />{t((tab.status === 'unknown' || tab.status === 'idle') && engine === 'mysql' && sessions.current.has(tab.id) ? 'Console session open' : tab.status ? sessionLabels[tab.status] : sessions.current.has(tab.id) ? sessionLabels.idle : 'No active session')}{profile && <> <span className="status-separator">/</span> {profile.database}</>}</span><span>{profile ? engineNames[engine] : 'SQL'} <span className="status-separator">/</span> UTF-8 <span className="status-separator">/</span> <kbd>F6</kbd> {t('Switch panel')}</span></>}
    />
    {form && <ConnectionDialog profile={form.profile} credentialStorage={credentialStorage} onClose={() => setForm(null)} onSave={saveConnection} onTest={ipc.testConnection} onOpenCa={ipc.openCaFile} onChooseSsh={ipc.chooseSshFile} onChooseSqlite={ipc.chooseSqliteFile} onForgetEntra={forgetEnterpriseSignIn} onRemove={removeConnection} />}
    {removing && <TableDialog title="Removing connection" busy onClose={() => {}}
      // Chromium closes a dialog on a repeated Escape even when cancel is prevented.
      onKeyDown={event => { if (event.key === 'Escape') event.preventDefault(); }}>
      <div className="table-dialog-content"><p role="status" tabIndex={-1} data-autofocus>{t('Rowquill accepts input again when this finishes.')}</p></div>
    </TableDialog>}
    {historyOpen && <HistoryPanel profiles={profiles} initialConnection={profile?.id} onClose={() => setHistoryOpen(false)} onOpen={openHistory} />}
    {details && <ObjectDetails object={details} engine={engineOf(profiles.find(item => item.id === details.connectionId))} close={() => setDetails(undefined)} follow={setDetails} onDebug={ipc.desktopAvailable ? openDebugger : undefined} />}
    {debuggerPanel && <PlpgsqlDebugger key={debuggerPanel.id} object={debuggerPanel.object} workspaceId={debuggerPanel.id} onClose={closeDebugger} />}
    {schemaTools && <SchemaTools initialMode={schemaTools.mode} initial={schemaTools.initial} activeProfile={profile?.id} profiles={profiles}
      onClose={() => setSchemaTools(undefined)} onOpen={object => { setSchemaTools(undefined); openTable(object); }}
      onDetails={object => { setSchemaTools(undefined); setDetails(object); }}
      onDraft={(scope, sql) => { setSchemaTools(undefined); createConsole(scope.connectionId, `Migration · ${scope.name}`, sql); }} />}
    {dataTools && <DataTools mode={dataTools.mode} object={dataTools.object} profiles={profiles}
      onClose={() => setDataTools(undefined)} onBusy={value => { dataToolBusy.current = value; }} />}
    {operations === 'git' && <GitWorkspace selection={gitSelection} onSelect={setGitSelection} onOpen={openGitFile} onClose={() => setOperations(undefined)} />}
    {operations === 'activity' && <ServerActivity profiles={profiles} activeId={profile?.id} onClose={() => setOperations(undefined)} />}
    {operations === 'cross-source' && <CrossSource profiles={profiles} activeId={profile?.id} density={layout.density} onDensity={density => setLayout(current => ({ ...current, density }))} onClose={() => setOperations(undefined)} />}
    {ide && <SqlIdeDialog request={ide} onClose={() => setIde(undefined)}
      onInspect={report => setInspected({ request: ide, issues: report.issues })}
      onApply={edits => applyIdeEdits(ide, edits)}
      onJump={(start, end) => { setIde(undefined); jump({ tabId: ide.tabId, label: '', selection: { anchorUtf16: start, focusUtf16: end } }); }} />}
    {keymapOpen && <KeymapSettings actions={keymapActions} overrides={settings.keymap} onClose={() => setKeymapOpen(false)} onApply={keymap => { updateSettings(current => ({ ...current, keymap })); setKeymapOpen(false); }} />}
    {helpOpen && <HelpPanel actions={actions.list()} onClose={() => setHelpOpen(false)} />}
    {snippetsOpen && <SnippetsPanel sql={selectedSql(tab) || tab.text} snippets={settings.snippets} bookmarks={settings.bookmarks} close={() => setSnippetsOpen(false)}
      save={(title, sql) => updateSettings(current => ({ ...current, snippets: [...current.snippets, { id: crypto.randomUUID(), title, sql }] }))}
      remove={id => updateSettings(current => ({ ...current, snippets: current.snippets.filter(item => item.id !== id) }))}
      open={item => { createConsole(tab.connectionId, item.title, item.sql); setSnippetsOpen(false); }} jump={jump}
      removeBookmark={mark => updateSettings(current => ({ ...current, bookmarks: current.bookmarks.filter(item => item !== mark) }))} />}
    {usages !== undefined && <TableDialog title="Find usages in workspace" onClose={() => setUsages(undefined)}>
      <div className="table-dialog-content productivity-list"><input aria-label="Find SQL text" placeholder="SQL text in open tabs" data-autofocus value={usages} onChange={event => setUsages(event.target.value)} />
        {usageMatches.length ? usageMatches.map(item => <button key={`${item.tabId}:${item.selection.focusUtf16}`} className="quiet-button" onClick={() => jump(item)}>{item.label}</button>) : <p>No matches in open tabs.</p>}
      </div>
    </TableDialog>}
    {explainConfirm && <ExplainConfirmation sql={explainConfirm.sql} onCancel={() => setExplainConfirm(undefined)} onConfirm={() => {
      executeExplain(explainConfirm.tab, explainConfirm.sql, 'analyze', true); setExplainConfirm(undefined);
    }} />}
  </LocaleContext.Provider>;
}
