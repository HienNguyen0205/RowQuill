import { ChevronDown, CircleAlert, Database, FileCode2, FolderOpen, Moon, PanelLeft, Play, Plus, Save, Square, Sun, X } from 'lucide-react';
import { lazy, Suspense, useEffect, useRef, useState } from 'react';
import { ConnectionDialog } from '../features/connections/ConnectionDialog';
import { connectionRequiresReconnect, environmentLabels } from '../features/connections/connections';
import { exportSqlText, importSqlText } from '../features/editor/sqlText';
import { ResultsPreview } from '../features/results/ResultsPreview';
import { emptyResult, updateResult, type ResultState } from '../features/results/results';
import * as ipc from '../ipc/client';
import { errorMessage, type AppError, type ConnectionProfile, type QueryEvent, type StatementSpan, type TextSelection } from '../ipc/contracts';
import { ActionRegistry } from './actions';
import { WorkspaceShell } from './Shell';
import { strings } from './strings';

const SqlEditor = lazy(() => import('../features/editor/SqlEditor'));
const example = 'SELECT\n  current_database() AS database,\n  current_user AS username,\n  now() AS connected_at;';
const origin: TextSelection = { anchorUtf16: 0, focusUtf16: 0 };

interface ConsoleTab {
  id: string;
  title: string;
  savedText: string;
  eol: '\n' | '\r\n';
  text: string;
  connectionId: string;
  selection: TextSelection;
  result: ResultState;
  resultId?: string;
  resultSource?: string;
  issue?: { offset: number; message: string };
}

interface ActiveRun { id: string; started: boolean; cancelled: boolean }

function newTab(title: string, connectionId = '', text = ''): ConsoleTab {
  const imported = importSqlText(text);
  return { id: crypto.randomUUID(), title, savedText: imported.text, ...imported, connectionId, selection: origin, result: emptyResult };
}

function useTheme() {
  const [theme, setTheme] = useState<'dark' | 'light'>(() => localStorage.getItem('rowquill.theme') === 'light' ? 'light' : 'dark');
  useEffect(() => { document.documentElement.dataset.theme = theme; localStorage.setItem('rowquill.theme', theme); }, [theme]);
  return [theme, () => setTheme(current => current === 'dark' ? 'light' : 'dark')] as const;
}

export function App() {
  const [tabs, setTabs] = useState<ConsoleTab[]>(() => [newTab('Console 1', '', example)]);
  const [activeId, setActiveId] = useState(() => tabs[0].id);
  const [profiles, setProfiles] = useState<ConnectionProfile[]>([]);
  const [form, setForm] = useState<{ profile: ConnectionProfile | null } | null>(null);
  const [explorerHidden, setExplorerHidden] = useState(false);
  const [theme, toggleTheme] = useTheme();
  const [notice, setNotice] = useState('');
  const [highlight, setHighlight] = useState<{ tabId: string; span: StatementSpan }>();
  const tabCounter = useRef(1);
  const sessions = useRef(new Map<string, string>());
  const runs = useRef(new Map<string, ActiveRun>());
  const tab = tabs.find(item => item.id === activeId) ?? tabs[0];
  const profile = profiles.find(item => item.id === tab.connectionId);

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
      void ipc.resolveStatement(tab.text, tab.selection).then(span => { if (valid) setHighlight({ tabId: tab.id, span }); })
        .catch(() => { if (valid) setHighlight(undefined); });
    }, 110);
    return () => { valid = false; window.clearTimeout(timer); };
  }, [tab.id, tab.text, tab.selection]);

  function changeTab(id: string, update: (current: ConsoleTab) => ConsoleTab) {
    setTabs(list => list.map(current => current.id === id ? update(current) : current));
  }

  function createConsole(connectionId = tab.connectionId, name?: string, text?: string) {
    const next = newTab(name ?? `Console ${++tabCounter.current}`, connectionId, text);
    setTabs(current => [...current, next]);
    setActiveId(next.id);
  }

  function forgetSession(id: string) {
    const current = sessions.current.get(id);
    sessions.current.delete(id);
    if (current) void ipc.closeSession(current).catch(error => setNotice(errorMessage(error)));
  }

  function closeTab(closing: ConsoleTab) {
    if (closing.text !== closing.savedText && !window.confirm(`Close ${closing.title} and discard unsaved changes?`)) return;
    runs.current.delete(closing.id);
    forgetSession(closing.id);
    const next = tabs.filter(item => item.id !== closing.id);
    if (!next.length) next.push(newTab(`Console ${++tabCounter.current}`, closing.connectionId));
    if (tab.id === closing.id) setActiveId(next[Math.min(tabs.indexOf(closing), next.length - 1)].id);
    setTabs(next);
  }

  function assignConnection(connectionId: string) {
    if (connectionId === tab.connectionId || runs.current.has(tab.id)) return;
    forgetSession(tab.id);
    changeTab(tab.id, item => ({ ...item, connectionId }));
  }

  async function runStatement() {
    if (!ipc.desktopAvailable || !profile || !tab.text.trim() || runs.current.has(tab.id)) return;
    const context = { id: crypto.randomUUID(), started: false, cancelled: false };
    const snapshot = { ...tab };
    const source = `${profile.label} / ${profile.database}`;
    runs.current.set(tab.id, context);
    changeTab(tab.id, item => ({ ...item, result: { ...emptyResult, status: 'running' }, resultId: context.id, resultSource: source, issue: undefined }));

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
        return { ...item, result, issue: offset !== undefined && snapshot.text === item.text
          ? { offset: span.startUtf16 + offset, message: result.error!.message } : item.issue };
      });
      if (event.type === 'rows') void ipc.ackRows(event.runId, event.batchSeq).catch(error => setNotice(errorMessage(error)));
    }

    function abandoned() { return runs.current.get(snapshot.id) !== context || context.cancelled; }
    try {
      const span = await ipc.resolveStatement(snapshot.text, snapshot.selection);
      if (abandoned()) return;
      let session = sessions.current.get(snapshot.id);
      if (!session) {
        session = await ipc.openSession(profile.id);
        if (abandoned()) { await ipc.closeSession(session); return; }
        sessions.current.set(snapshot.id, session);
      }
      context.started = true;
      await ipc.startQuery(session, context.id, snapshot.text.slice(span.startUtf16, span.endUtf16), event => handle(event, span));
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

  function cancelStatement() {
    const context = runs.current.get(tab.id);
    if (!context || context.cancelled) return;
    context.cancelled = true;
    changeTab(tab.id, item => ({ ...item, result: { ...item.result, status: 'cancelling' } }));
    if (context.started) void ipc.cancelQuery(context.id).catch(error => setNotice(errorMessage(error)));
  }

  async function openFile() {
    try { const file = await ipc.openSqlFile(); if (file) createConsole(tab.connectionId, file.name, file.text); }
    catch (error) { setNotice(errorMessage(error)); }
  }

  async function saveFile() {
    const text = tab.text;
    try {
      const name = await ipc.saveSqlFile(tab.title.endsWith('.sql') ? tab.title : `${tab.title}.sql`, exportSqlText(text, tab.eol));
      if (name) changeTab(tab.id, item => ({ ...item, title: name, savedText: text }));
    } catch (error) { setNotice(errorMessage(error)); }
  }

  async function saveConnection(connection: ConnectionProfile, credential: Parameters<typeof ipc.saveProfile>[1]) {
    const previous = form?.profile;
    const reconnect = previous && (connectionRequiresReconnect(previous, connection) || credential.kind !== 'keep');
    if (reconnect && tabs.some(item => item.connectionId === connection.id && runs.current.has(item.id))) {
      throw new Error('Wait for queries on this connection to finish before changing its connection settings.');
    }
    const saved = await ipc.saveProfile(connection, credential);
    if (reconnect) {
      tabs.filter(item => item.connectionId === saved.id).forEach(item => forgetSession(item.id));
    }
    setProfiles(current => [...current.filter(item => item.id !== saved.id), saved].sort((a, b) => a.label.localeCompare(b.label)));
    setForm(null);
    if (!form?.profile) {
      if (runs.current.has(tab.id)) createConsole(saved.id);
      else assignConnection(saved.id);
    }
  }

  const busy = tab.result.status === 'running' || tab.result.status === 'cancelling';
  const runReason = !ipc.desktopAvailable ? 'Available in the Rowquill desktop app.' : !profile ? strings.connectFirst
    : busy ? strings.runInProgress : !tab.text.trim() ? strings.statementFirst : '';
  const actions = new ActionRegistry();
  actions.register({ id: 'run', labelKey: 'run', shortcut: 'Ctrl+Enter', isEnabled: () => !runReason, disabledReason: () => runReason, run: () => void runStatement() });
  actions.register({ id: 'stop', labelKey: 'stop', shortcut: 'Ctrl+Shift+F2', isEnabled: () => tab.result.status === 'running', disabledReason: () => strings.noRun, run: cancelStatement });
  actions.register({ id: 'console', labelKey: 'newConsole', shortcut: 'Ctrl+T', isEnabled: () => true, run: () => createConsole() });
  actions.register({ id: 'connection', labelKey: 'newConnection', shortcut: 'Ctrl+Shift+N', isEnabled: () => ipc.desktopAvailable, run: () => setForm({ profile: null }) });
  actions.register({ id: 'open', labelKey: 'openFile', shortcut: 'Ctrl+O', isEnabled: () => ipc.desktopAvailable, run: () => void openFile() });
  actions.register({ id: 'save', labelKey: 'saveFile', shortcut: 'Ctrl+S', isEnabled: () => ipc.desktopAvailable, run: () => void saveFile() });
  actions.register({ id: 'theme', labelKey: 'toggleTheme', isEnabled: () => true, run: toggleTheme });
  actions.register({ id: 'explorer', labelKey: 'toggleExplorer', shortcut: 'Ctrl+B', isEnabled: () => true, run: () => setExplorerHidden(current => !current) });

  const groups = [...new Set(profiles.map(item => item.group || 'Saved connections'))];
  return <>
    <WorkspaceShell activeTabId={tab.id} actions={actions} explorerHidden={explorerHidden}
      context={<span className="context-label" title={profile ? `${profile.host}:${profile.port}` : undefined}><span className={`connection-dot ${profile?.environment ?? 'unassigned'}`} />{profile ? environmentLabels[profile.environment] : 'No connection'}</span>}
      controls={<><button className="icon-button" onClick={() => setExplorerHidden(current => !current)} aria-label={strings.toggleExplorer} title={`${strings.toggleExplorer} (Ctrl+B)`}><PanelLeft size={16} /></button><button className="icon-button" onClick={toggleTheme} aria-label={strings.toggleTheme} title={strings.toggleTheme}>{theme === 'dark' ? <Sun size={16} /> : <Moon size={16} />}</button></>}
      explorer={<><div className="explorer-heading"><h2>{strings.connections}</h2><button className="icon-button" disabled={!ipc.desktopAvailable} onClick={() => setForm({ profile: null })} aria-label={strings.newConnection} title={strings.newConnection}><Plus size={16} /></button></div>
        {profiles.length ? <div className="sources-list">{groups.map(group => <div className="source-group" key={group}><h3><ChevronDown size={13} />{group}</h3>{profiles.filter(item => (item.group || 'Saved connections') === group).map(item => <div className={`source-row${item.id === tab.connectionId ? ' selected' : ''}`} key={item.id}><button className="source-name" onClick={() => assignConnection(item.id)} onDoubleClick={() => createConsole(item.id)} disabled={busy}><Database size={15} /><span>{item.label}<small>{item.database} · {item.host}</small></span></button><button className="icon-button source-options" aria-label={`Edit ${item.label}`} title={`Edit ${item.label}`} onClick={() => setForm({ profile: item })}>···</button></div>)}</div>)}</div>
          : <div className="source-empty"><span className="section-icon"><Database size={19} /></span><h3>No connections yet</h3><p>{ipc.desktopAvailable ? 'Add a PostgreSQL connection to start running SQL.' : 'Open the desktop app to connect to PostgreSQL.'}</p><button className="quiet-button" disabled={!ipc.desktopAvailable} onClick={() => setForm({ profile: null })}><Plus size={14} />{strings.newConnection}</button></div>}</>}
      tabs={<div className="tabbar"><div role="tablist" aria-label="SQL consoles" className="console-tabs" onKeyDown={event => {
        if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return;
        const index = tabs.findIndex(item => item.id === tab.id);
        const next = tabs[(index + (event.key === 'ArrowLeft' ? -1 : 1) + tabs.length) % tabs.length];
        event.preventDefault(); setActiveId(next.id); document.getElementById(`tab-${next.id}`)?.focus();
      }}>{tabs.map(item => <div className={`tab-container${item.id === tab.id ? ' active' : ''}`} key={item.id}>
        <button type="button" role="tab" tabIndex={item.id === tab.id ? 0 : -1} aria-selected={item.id === tab.id} id={`tab-${item.id}`} onClick={() => setActiveId(item.id)} title={item.title}><FileCode2 size={15} /><span>{item.title}</span>{item.text !== item.savedText && <span className="dirty-dot" aria-label="Unsaved changes" />}</button>
        <button className="icon-button close-tab" aria-label={`Close ${item.title}`} title={`Close ${item.title}`} onClick={() => closeTab(item)}><X size={13} /></button>
      </div>)}</div><button className="icon-button add-tab" aria-label={strings.newConsole} title={`${strings.newConsole} (Ctrl+T)`} onClick={() => createConsole()}><Plus size={16} /></button></div>}
      toolbar={<><div className="runbar"><button className="primary-button" title={runReason || `${strings.run} (Ctrl+Enter)`} disabled={!!runReason} onClick={() => void runStatement()}><Play size={14} fill="currentColor" />Run <kbd>Ctrl Enter</kbd></button><button className="icon-button stop-button" aria-label={strings.stop} title={`${strings.stop} (Ctrl+Shift+F2)`} disabled={tab.result.status !== 'running'} onClick={cancelStatement}><Square size={14} /></button>
        <div className="run-divider" /><Database size={15} className="toolbar-db" /><select className="profile-select" aria-label="Console connection" value={tab.connectionId} disabled={busy || !profiles.length} onChange={event => assignConnection(event.target.value)}><option value="">Select connection</option>{profiles.map(item => <option key={item.id} value={item.id}>{item.label} / {item.database}</option>)}</select><div className="run-spacer" />
        <button className="icon-button" disabled={!ipc.desktopAvailable} aria-label={strings.openFile} title={`${strings.openFile} (Ctrl+O)`} onClick={() => void openFile()}><FolderOpen size={17} /></button><button className="icon-button" disabled={!ipc.desktopAvailable} aria-label={strings.saveFile} title={`${strings.saveFile} (Ctrl+S)`} onClick={() => void saveFile()}><Save size={16} /></button></div>
        {notice && <div className="workspace-notice" role="alert"><CircleAlert size={15} />{notice}<button className="icon-button" aria-label="Dismiss notice" onClick={() => setNotice('')}><X size={14} /></button></div>}</>}
      editor={<Suspense fallback={<div className="editor-loading">Loading SQL editor…</div>}><SqlEditor tabId={tab.id} tabIds={tabs.map(item => item.id)} text={tab.text} theme={theme}
        span={highlight?.tabId === tab.id ? highlight.span : undefined} issue={tab.issue}
        onEdit={(id, text) => changeTab(id, item => ({ ...item, text, issue: undefined }))}
        onSelection={(id, selection) => changeTab(id, item => ({ ...item, selection }))} /></Suspense>}
      results={<ResultsPreview key={`${tab.id}:${tab.resultId ?? ''}`} result={tab.result} source={tab.resultSource} />}
      status={<><span><span className={`connection-dot ${sessions.current.has(tab.id) ? 'local' : 'unassigned'}`} />{sessions.current.has(tab.id) ? 'Session open' : 'No active session'}{profile && <> <span className="status-separator">/</span> {profile.database}</>}</span><span>PostgreSQL <span className="status-separator">/</span> UTF-8 <span className="status-separator">/</span> <kbd>F6</kbd> Switch panel</span></>}
    />
    {form && <ConnectionDialog profile={form.profile} onClose={() => setForm(null)} onSave={saveConnection} onTest={ipc.testConnection} onOpenCa={ipc.openCaFile} />}
  </>;
}
