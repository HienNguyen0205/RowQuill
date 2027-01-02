import { CircleAlert, Clock3, Database, FileCode2, FolderOpen, PanelLeft, Play, Plus, Save, Shield, Square, Table2, X } from 'lucide-react';
import { lazy, Suspense, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { ConnectionDialog, removeConfirmation } from '../features/connections/ConnectionDialog';
import { ProductionLock } from '../features/connections/ProductionLock';
import { SafetySettingsDialog } from '../features/connections/SafetySettingsDialog';
import { Welcome } from '../features/connections/Welcome';
import { PlpgsqlDebugger } from '../features/debugger/PlpgsqlDebugger';
import { connectionRequiresReconnect, engineNames, engineOf, environmentLabels } from '../features/connections/connections';
import { exportSqlText, importSqlText } from '../features/editor/sqlText';
import { sessionLabels, TransactionControls } from '../features/editor/TransactionControls';
import { QueryCountdown, TransactionTimeline } from '../features/editor/TransactionTimeline';
import { SnippetsPanel } from '../features/editor/SnippetsPanel';
import { TemplateLibrary } from '../features/editor/TemplateLibrary';
import type { QueryTemplate, ReleasedData, TemplateChange } from '../ipc/contracts';
import { SqlIdeDialog, type IdeRequest } from '../features/editor/SqlIdeDialog';
import { QueryParametersDialog } from '../features/editor/QueryParametersDialog';
import { applySqlEdits } from '../features/editor/sqlEdits';
import { ExplainConfirmation } from '../features/explain/ExplainPanel';
import { ImpactPreview } from '../features/editor/ImpactPreview';
import { Explorer } from '../features/explorer/Explorer';
import { GenerateSql, type GenerateRequest } from '../features/explorer/GenerateSql';
import { ObjectDetails } from '../features/explorer/ObjectDetails';
import { objectKey, qualifiedName } from '../features/explorer/objectSearch';
import { useGridPreferences } from '../features/explorer/useGridPreferences';
import { HistoryPanel } from '../features/history/HistoryPanel';
import { AuditPanel } from '../features/history/AuditPanel';
import { CrossSource } from '../features/operations/CrossSource';
import { ConsoleRefresh } from '../features/operations/RefreshControls';
import type { PinRequest } from '../features/operations/dashboard';
import { GitWorkspace } from '../features/operations/GitWorkspace';
import { ServerActivity } from '../features/operations/ServerActivity';
import { ResultsPreview } from '../features/results/ResultsPreview';
import { DataTools, type DataMode } from '../features/schema/DataTools';
import { DatabaseSearch } from '../features/schema/DatabaseSearch';
import { BackupRestore } from '../features/operations/BackupRestore';
import { Roles } from '../features/operations/Roles';
import { Generator } from '../features/schema/Generator';
import { Transfer } from '../features/schema/Transfer';
import { cancelBackup, cancelSearch } from '../ipc/management';
import { SchemaTools, type SchemaMode } from '../features/schema/SchemaTools';
import { TableTab } from '../features/table/TableTab';
import { TableDialog } from '../features/table/EditDiff';
import { emptyResult } from '../features/results/results';
import * as ipc from '../ipc/client';
import { errorMessage, type Bookmark, type ConnectionProfile, type CredentialStorage, type Engine, type GitSelection, type HistoryItem, type ObjectRef, type SqlDiagnostic, type SqlEdit, type SqlFile, type StatementSpan, type TextSelection, type WorkspaceSnapshot } from '../ipc/contracts';
import { ActionRegistry, isMac, shortcutLabel } from './actions';
import { pushClosed, type ClosedDraft } from './closedTabs';
import type { FavoriteAction, QueryParameterValues } from '../ipc/contracts';
import { HelpPanel } from './HelpPanel';
import { KeymapSettings, shortcutConflict } from './KeymapSettings';
import { SplitWorkspace } from './SplitWorkspace';
import { WorkspaceShell } from './Shell';
import { Menu } from './Menu';
import { inkState } from './InkLine';
import { TabInk } from './TabInk';
import { LocaleContext, localizeMessage, localizedStrings, type Locale } from './strings';
import { useConsoleSessions } from './useConsoleSessions';
import { defaultLayout, normalizeLayout, type ConsoleTab } from './workspaceModel';
import { useStableHandlers } from './useStableHandlers';
import { useWorkspacePersistence } from './useWorkspacePersistence';

const SqlEditor = lazy(() => import('../features/editor/SqlEditor'));
const Dashboard = lazy(() => import('../features/operations/DashboardView'));
const example = 'SELECT 1 AS ready;';
const origin: TextSelection = { anchorUtf16: 0, focusUtf16: 0 };

function newTab(title: string, connectionId = '', text = ''): ConsoleTab {
  const imported = importSqlText(text);
  return { id: crypto.randomUUID(), title, savedText: imported.text, ...imported, connectionId, selection: origin, result: emptyResult };
}

export function App() {
  const [tabs, setTabs] = useState<ConsoleTab[]>(() => [newTab('Console 1', '', example)]);
  const [activeId, setActiveId] = useState(() => tabs[0].id);
  const [profiles, setProfiles] = useState<ConnectionProfile[]>([]);
  const [profilesLoaded, setProfilesLoaded] = useState(false);
  const [form, setForm] = useState<{ profile: ConnectionProfile | null; engine?: Engine } | null>(null);
  const localePicker = useRef<HTMLSelectElement>(null);
  const rowEntrances = useRef(new Map<string, number>());
  const [removing, setRemoving] = useState(false);
  const [layout, setLayout] = useState(() => ({ ...defaultLayout, theme: localStorage.getItem('rowquill.theme') === 'light' ? 'light' as const : 'dark' as const }));
  const [searchOpen, setSearchOpen] = useState(false);
  const [searchSeed, setSearchSeed] = useState('');
  const [historyOpen, setHistoryOpen] = useState(false);
  const [auditOpen, setAuditOpen] = useState(false);
  const [safetyConnection, setSafetyConnection] = useState<string>();
  const [protectedBookmarks, setProtectedBookmarks] = useState<ReadonlySet<string>>(() => new Set());
  const [closedTabs, setClosedTabs] = useState<ClosedDraft[]>([]);
  const reopeningTab = useRef(false);
  const [catalogEpoch, setCatalogEpoch] = useState(0);
  const [notice, setNotice] = useState('');
  const { preferences, change: changeGridPreferences } = useGridPreferences(catalogEpoch, setNotice);
  const [missingFavorites, setMissingFavorites] = useState<ReadonlySet<string>>(() => new Set());
  const [generate, setGenerate] = useState<GenerateRequest>();
  const latestProfiles = useRef(profiles);
  latestProfiles.current = profiles;
  const [dirtyTables, setDirtyTables] = useState<string[]>([]);
  const [tableRevisions, setTableRevisions] = useState<Record<string, number>>({});
  const [details, setDetails] = useState<ObjectRef>();
  const [debuggerPanel, setDebuggerPanel] = useState<{ object: ObjectRef; id: string }>();
  const debuggerWorkspace = useRef<string | undefined>(undefined);
  const [schemaTools, setSchemaTools] = useState<{ mode: SchemaMode; initial?: ObjectRef }>();
  const [dataTools, setDataTools] = useState<{ mode: DataMode; object: ObjectRef }>();
  const [operations, setOperations] = useState<'git' | 'activity' | 'cross-source' | 'dashboard' | 'search' | 'backup' | 'roles'>();
  const [managementTable, setManagementTable] = useState<{ kind: 'generate' | 'transfer'; object: ObjectRef }>();
  const [pinRequest, setPinRequest] = useState<PinRequest>();
  const [refreshVersions, setRefreshVersions] = useState<Record<string, number>>({});
  const [gitSelection, setGitSelection] = useState<GitSelection>();
  const [credentialStorage, setCredentialStorage] = useState<CredentialStorage>('session');
  const [ide, setIde] = useState<IdeRequest>();
  const [inspected, setInspected] = useState<{ request: IdeRequest; issues: SqlDiagnostic[] }>();
  const dataToolBusy = useRef(false);
  const [keymapOpen, setKeymapOpen] = useState(false);
  const [helpOpen, setHelpOpen] = useState(false);
  const [snippetsOpen, setSnippetsOpen] = useState(false);
  const [templatesOpen, setTemplatesOpen] = useState<{ initial?: string }>();
  const [templates, setTemplates] = useState<QueryTemplate[]>([]);
  const [usages, setUsages] = useState<string>();
  const [paletteHistory, setPaletteHistory] = useState<HistoryItem[]>([]);
  const [highlight, setHighlight] = useState<{ tabId: string; span: StatementSpan }>();
  const tabCounter = useRef(1);
  const tableEdits = useRef(new Set<string>());
  const tableWrites = useRef(new Set<string>());
  const openTabs = useRef(tabs);
  openTabs.current = tabs;
  useEffect(() => {
    const runs = new Set(tabs.map(item => item.resultId));
    for (const key of rowEntrances.current.keys()) {
      if (!runs.has(key.split(':')[0])) rowEntrances.current.delete(key);
    }
  }, [tabs]);

  const tab = tabs.find(item => item.id === activeId) ?? tabs[0];
  const persistence = useWorkspacePersistence({ activeId: tab.id, tabs, layout, restore, notify: setNotice });
  const { ready, settingsReady, settings, updateSettings } = persistence;
  useEffect(() => {
    if (!ipc.desktopAvailable) return;
    let live = true;
    void ipc.queryTemplates().then(items => { if (live) setTemplates(items); })
      .catch(error => { if (live) setNotice(errorMessage(error)); });
    return () => { live = false; };
  }, []);

  async function mutateTemplates(change: TemplateChange) {
    const items = await ipc.queryTemplates(change);
    setTemplates(items);
    const id = change.kind === 'delete' ? change.id : change.template.id;
    updateSettings(current => {
      if (!Object.hasOwn(current.keymap, 'template-' + id)) return current;
      const keymap = { ...current.keymap };
      delete keymap['template-' + id];
      return { ...current, keymap };
    });
  }
  const explorerHandlers = useStableHandlers({
    onCloseSearch: () => setSearchOpen(false),
    onOpenSearch: () => { setSearchSeed(''); setSearchOpen(true); },
    onAdd: () => setForm({ profile: null }),
    onActivate: assignConnection,
    onEdit: (item: ConnectionProfile) => setForm({ profile: item }),
    onRemove: (item: ConnectionProfile) => { if (window.confirm(t(removeConfirmation))) void removeConnection(item.id).catch(error => setNotice(errorMessage(error))); },
    onPreview: (object: ObjectRef) => void openPreview(object),
    onBrowse: openTable,
    onDetails: setDetails,
    onDraft: openObjectDraft,
    onGenerate: (object: ObjectRef) => setGenerate({ object }),
    onFavorite: (object: ObjectRef, action: FavoriteAction) => {
      const expected = profiles.find(item => item.id === object.connectionId);
      if (expected) changeGridPreferences(() => ipc.changeFavorite(object, action, expected));
    },
    onOpenFavorite: (object: ObjectRef) => void openFavorite(object),
    onDebug: openDebugger,
    onSchemaTools: (mode: SchemaMode, initial: ObjectRef) => setSchemaTools({ mode, initial }),
    onDataTools: (mode: DataMode, object: ObjectRef) => setDataTools({ mode, object }),
  });
  const { onDebug, ...explorerActions } = explorerHandlers;

  function restore(snapshot: WorkspaceSnapshot) {
    setLayout(normalizeLayout(snapshot.layout));
    if (!snapshot.tabs.length) return;
    setTabs(snapshot.tabs.map(draft => ({ ...draft, restored: true, result: emptyResult })));
    setActiveId(snapshot.activeId);
    tabCounter.current = Math.max(1, ...snapshot.tabs.map(item => Number(/^Console (\d+)$/.exec(item.title)?.[1] ?? 0)));
  }
  const profile = profiles.find(item => item.id === tab.connectionId);
  const safetyProfile = profiles.find(item => item.id === safetyConnection);
  const engine = engineOf(profile);
  const postgresTools = engine === 'postgres';
  const { theme } = layout;
  const locale = settings.locale ?? 'en-US';
  const strings = localizedStrings(locale);
  const t = (message: string) => localizeMessage(message, locale);
  const consoles = useConsoleSessions({ profiles, tabs, currentTab: id => openTabs.current.find(item => item.id === id), changeTab, notify: setNotice, t });
  const setExplorerHidden = (update: (current: boolean) => boolean) => setLayout(current => ({ ...current, explorerHidden: update(current.explorerHidden) }));
  const toggleTheme = () => setLayout(current => ({ ...current, theme: current.theme === 'dark' ? 'light' : 'dark' }));

  useLayoutEffect(() => { document.documentElement.dataset.theme = theme; localStorage.setItem('rowquill.theme', theme); }, [theme]);
  useLayoutEffect(() => { document.documentElement.lang = locale; }, [locale]);

  useEffect(() => {
    if (!ipc.desktopAvailable) return;
    const listener = ipc.onSafetyEvent('safety-warning', setNotice);
    return () => { void listener.then(unlisten => unlisten(), () => {}); };
  }, []);

  useEffect(() => {
    if (!ipc.desktopAvailable) return;
    let active = true;
    void ipc.appInfo().then(info => { if (active) setCredentialStorage(info.credentialStorage); }).catch(() => {});
    const listener = ipc.onWindowClose(async event => {
      // This effect runs once, so the locale comes from the settings ref rather than the captured t().
      const say = (message: string) => localizeMessage(message, persistence.locale());
      if (tableWrites.current.size) { event.preventDefault(); setNotice(say('Wait for the table transaction to finish.')); return; }
      const stopDataTool = dataToolBusy.current;
      if (stopDataTool && !window.confirm(say('A data tool is still running. Stop it and close RowQuill?'))) { event.preventDefault(); return; }
      if (openTabs.current.some(item => consoles.holdsWork(item) || consoles.isToolRunning(item.id)) && !window.confirm(say('Some consoles have a running query or an open transaction. Close RowQuill and lose uncommitted work?'))) { event.preventDefault(); return; }
      if (tableEdits.current.size && !window.confirm(say('Close RowQuill and discard unapplied table changes?'))) { event.preventDefault(); return; }
      if (persistence.losesSql() && !window.confirm(say('RowQuill could not restore the saved workspace, so these tabs will not be saved. Close and lose unsaved SQL?'))) {
        event.preventDefault();
        return;
      }
      try {
        // Only after every prompt is accepted, so declining a later one keeps the export running.
        if (stopDataTool) await ipc.cancelTableExport();
        if (debuggerWorkspace.current) {
          try { await ipc.closePlpgsqlDebugger(debuggerWorkspace.current); }
          finally { setDebuggerPanel(undefined); }
        }
        await persistence.flush();
        // Last, so a failed save keeps the queries running.
        await consoles.stopAll();
        setClosedTabs([]);
      }
      catch (error) { event.preventDefault(); setNotice(errorMessage(error)); }
    });
    void listener.catch(error => { if (active) setNotice(errorMessage(error)); });
    return () => { active = false; void listener.then(unlisten => unlisten()).catch(() => {}); };
  }, []);

  useLayoutEffect(() => { consoles.acknowledge(tabs); }, [tabs]);

  useEffect(() => {
    if (!ipc.desktopAvailable) return;
    const invalidate = (connectionId: string, masking: boolean) => {
      const affected = openTabs.current.filter(item => item.connectionId === connectionId);
      consoles.invalidateData(connectionId, affected);
      setRefreshVersions(current => ({ ...current, [connectionId]: (current[connectionId] ?? 0) + 1 }));
      setTabs(items => items.map(item => item.connectionId === connectionId ? {
        ...item, result: emptyResult, resultId: undefined, resultSource: undefined, resultQuery: undefined, pinned: undefined, comparing: false,
        plan: undefined, planSource: undefined, issue: undefined, generatedBindings: undefined, referenceFilters: undefined, queryDeadline: undefined,
      } : item));
      setTableRevisions(current => ({ ...current, [connectionId]: (current[connectionId] ?? 0) + 1 }));
      for (const item of affected) if (!tableWrites.current.has(item.id)) markTableDirty(item.id, false);
      void cancelSearch().catch(() => {});
      void cancelBackup().catch(() => {});
      setManagementTable(current => current?.object.connectionId === connectionId ? undefined : current);
      setOperations(current => current === 'activity' || current === 'cross-source' || current === 'search' || current === 'backup' || current === 'roles' ? undefined : current);
      setSchemaTools(undefined);
      setDetails(current => current?.connectionId === connectionId ? undefined : current);
      setGenerate(current => current?.object.connectionId === connectionId ? undefined : current);
      setDataTools(undefined);
      if (dataToolBusy.current) void ipc.cancelTableExport().catch(() => {});
      setDebuggerPanel(current => current?.object.connectionId === connectionId ? undefined : current);
      setHistoryOpen(false);
      setPaletteHistory(current => current.filter(item => item.connectionId !== connectionId));
      if (masking) {
        setSnippetsOpen(false);
        setProtectedBookmarks(current => new Set([...current, ...affected.map(item => item.id)]));
        setClosedTabs(current => current.filter(item => item.connectionId !== connectionId));
        setNotice(localizeMessage('Data masking changed. Previous results and saved previews were hidden. Files and clipboard contents already copied remain available.', persistence.locale()));
      }
    };
    const listeners = [ipc.onSafetyEvent('safety-data-invalidated', id => invalidate(id, false)),
      ipc.onSafetyEvent('safety-masking-changed', id => invalidate(id, true))];
    return () => { for (const listener of listeners) void listener.then(unlisten => unlisten()).catch(() => {}); };
  }, []);

  useEffect(() => {
    if (!ipc.desktopAvailable) return;
    let valid = true;
    void ipc.listProfiles().then(list => { if (valid) { setProfiles(list); setProfilesLoaded(true); } }).catch(error => { if (valid) setNotice(errorMessage(error)); });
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

  function createConsole(connectionId = tab.connectionId, name?: string, text?: string, path?: string, bindings?: QueryParameterValues, diskRevision?: string) {
    const next = { ...newTab(name ?? `Console ${++tabCounter.current}`, connectionId, text), path, diskRevision,
      generatedBindings: text && bindings ? { connectionId, sql: text, values: bindings } : undefined };
    setTabs(current => [...current, next]);
    setActiveId(next.id);
  }

  async function openFavorite(object: ObjectRef) {
    const source = latestProfiles.current.find(item => item.id === object.connectionId);
    if (!source || source.database !== object.database || !object.schema) return;
    const key = objectKey(object);
    try {
      const currentPreferences = await ipc.gridPreferences();
      if (!currentPreferences.favorites.some(item => objectKey(item) === key)) {
        changeGridPreferences(ipc.gridPreferences);
        return;
      }
      const { objects } = await ipc.listChildren({ kind: 'schema', schema: object.schema, name: object.schema,
        database: object.database, connectionId: object.connectionId }, true);
      if (latestProfiles.current.find(item => item.id === source.id) !== source) return;
      const current = objects.find(item => objectKey(item) === key);
      setMissingFavorites(existing => {
        const next = new Set(existing);
        if (current) next.delete(key); else next.add(key);
        return next;
      });
      if (!current) { setNotice(t('Object not found')); return; }
      if (current.kind === 'function') setDetails(current);
      else openTable(current);
    } catch (error) { setNotice(errorMessage(error)); }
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

  // Filters inside the updater: updates of other tabs can still be queued, and an absolute list would drop them.
  function dropTabs(ids: ReadonlySet<string>, connectionId: string) {
    const kept = openTabs.current.filter(item => !ids.has(item.id));
    const spare = newTab(`Console ${tabCounter.current + 1}`, connectionId);
    if (!kept.length) { tabCounter.current++; kept.push(spare); }
    setTabs(current => { const next = current.filter(item => !ids.has(item.id)); return next.length ? next : [spare]; });
    return kept;
  }

  function closeTab(closing: ConsoleTab) {
    if (consoles.isToolRunning(closing.id) && !consoles.isToolStoppable(closing.id)) { setNotice(t('Wait for the console tool to finish.')); return; }
    if (tableWrites.current.has(closing.id)) { setNotice(t('Wait for the table transaction to finish.')); return; }
    if (consoles.holdsWork(closing) && !window.confirm(t('This console has a running query or an open transaction. Close it and lose uncommitted work?'))) return;
    if (tableEdits.current.has(closing.id) && !window.confirm(t('Close {title} and discard unapplied table changes?').replace('{title}', () => closing.title))) return;
    if (closing.text !== closing.savedText && !window.confirm(t('Close {title} and discard unsaved changes?').replace('{title}', () => closing.title))) return;
    markTableDirty(closing.id, false);
    if (settings.splitTabId === closing.id || settings.bookmarks.some(mark => mark.tabId === closing.id)) {
      updateSettings(current => ({ ...current, splitTabId: current.splitTabId === closing.id ? null : current.splitTabId, bookmarks: current.bookmarks.filter(mark => mark.tabId !== closing.id) }));
    }
    if (ipc.desktopAvailable) void ipc.releaseResult(closing.id).catch(error => setNotice(errorMessage(error)));
    consoles.close(closing.id);
    const next = dropTabs(new Set([closing.id]), closing.connectionId);
    setClosedTabs(current => pushClosed(current, closing));
    if (tab.id === closing.id) setActiveId(next[Math.min(tabs.indexOf(closing), next.length - 1)].id);
  }

  async function reopenClosed() {
    const [closed, ...remaining] = closedTabs;
    if (!closed || reopeningTab.current) return;
    reopeningTab.current = true;
    setClosedTabs(remaining);
    try {
      const next: ConsoleTab = { ...closed, id: crypto.randomUUID(), result: emptyResult, restored: true };
      if (next.path && (!next.diskRevision || !ipc.desktopAvailable ||
        !await ipc.sqlFileUnchanged(next.path, next.diskRevision).catch(() => false))) {
        next.title = t('{title} (recovered)').replace('{title}', () => next.title);
        next.path = undefined;
        next.diskRevision = undefined;
        next.savedText = '';
        setNotice(t('The original file could not be verified. Your SQL was opened in a recovered draft.'));
      }
      if (!latestProfiles.current.some(item => item.id === next.connectionId)) next.connectionId = '';
      setTabs(current => [...current, next]);
      setActiveId(next.id);
    } finally {
      reopeningTab.current = false;
    }
  }

  function assignConnection(connectionId: string) {
    if (connectionId === tab.connectionId || tab.preview || tab.table || consoles.isBusy(tab.id)) return;
    if (consoles.holdsWork(tab) && !window.confirm(t('Changing the connection closes this session. Lose uncommitted work?'))) return;
    consoles.close(tab.id);
    changeTab(tab.id, item => ({ ...item, connectionId, generatedBindings: undefined, result: emptyResult, resultId: undefined, resultSource: undefined, issue: undefined, plan: undefined, planSource: undefined }));
  }

  function toggleConsoleReadOnly() {
    if (tab.table || tab.preview || consoles.isBusy(tab.id)) return;
    if (consoles.holdsWork(tab) && !window.confirm(t('Changing read-only mode closes this session. Lose uncommitted work?'))) return;
    consoles.close(tab.id);
    changeTab(tab.id, item => ({ ...item, readOnly: !item.readOnly }));
  }

  async function openPreview(object: ObjectRef) {
    try {
      const sql = await ipc.previewObject(object);
      const next = { ...newTab(object.name, object.connectionId, sql), preview: true };
      setTabs(items => [...items, next]);
      setActiveId(next.id);
      await consoles.run(next);
    } catch (error) { setNotice(errorMessage(error)); }
  }

  function openTable(object: ObjectRef, referenceFilters?: ConsoleTab['referenceFilters']) {
    const previous = !referenceFilters && tabs.find(item => !item.referenceFilters && item.table && objectKey(item.table) === objectKey(object));
    if (previous) { setActiveId(previous.id); return; }
    const next = { ...newTab(object.name, object.connectionId), table: object, referenceFilters };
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
    const mark = { tabId: tab.id, label: `${tab.title} · ${t('Line')} ${line}`, selection: { ...tab.selection } };
    updateSettings(current => ({ ...current, bookmarks: [...current.bookmarks.filter(item => item.tabId !== mark.tabId || item.selection.focusUtf16 !== point), mark].slice(-200) }));
    setNotice(t('Bookmarked {label}').replace('{label}', () => mark.label));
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

  async function openFile() {
    try { const file = await ipc.openSqlFile(); if (file) createConsole(tab.connectionId, file.name, file.text, file.path, undefined, file.revision); }
    catch (error) { setNotice(errorMessage(error)); }
  }

  function openGitFile(file: SqlFile) {
    const comparable = (path: string | null | undefined) => credentialStorage === 'windows'
      ? path?.replaceAll('\\', '/').replace(/^\/\/\?\//, '').toLowerCase() : path;
    const existing = tabs.find(item => !item.preview && !item.table && comparable(item.path) === comparable(file.path));
    setOperations(undefined);
    if (existing) {
      const imported = importSqlText(file.text);
      if (existing.text === existing.savedText) {
        const clamp = (offset: number) => Math.min(offset, imported.text.length);
        changeTab(existing.id, item => ({ ...item, ...imported, savedText: imported.text, diskRevision: file.revision,
          issue: imported.text === item.text ? item.issue : undefined,
          selection: { anchorUtf16: clamp(item.selection.anchorUtf16), focusUtf16: clamp(item.selection.focusUtf16) },
        }));
      } else if (existing.text !== imported.text) {
        setNotice(t('This file differs from the version on disk. Your unsaved edits were kept.'));
      }
      setActiveId(existing.id);
    } else createConsole(tab.connectionId, file.name, file.text, file.path, undefined, file.revision);
    window.requestAnimationFrame(() => document.querySelector<HTMLElement>('.split-primary .monaco-editor textarea')?.focus());
  }

  async function saveFile() {
    const text = tab.text;
    try {
      const file = await ipc.saveSqlFile(tab.title.endsWith('.sql') ? tab.title : `${tab.title}.sql`, exportSqlText(text, tab.eol));
      if (file) changeTab(tab.id, item => ({ ...item, title: file.name, path: file.path, diskRevision: file.revision, savedText: text, restored: false }));
    } catch (error) { setNotice(errorMessage(error)); }
  }

  function showReleased(connectionId: string, { drafts, bookmarks }: ReleasedData) {
    const open = new Set(openTabs.current.filter(item => item.connectionId === connectionId).map(item => item.id));
    setProtectedBookmarks(current => new Set([...current].filter(id => !open.has(id))));
    if (drafts.length) setTabs(items => [...items, ...drafts.map(draft => ({ ...draft, restored: true, result: emptyResult }))]);
    if (bookmarks.length) updateSettings(current => ({ ...current, bookmarks: [...current.bookmarks, ...bookmarks] }));
  }

  async function saveConnection(connection: ConnectionProfile, credential: Parameters<typeof ipc.saveProfile>[1], sshCredential?: Parameters<typeof ipc.saveProfile>[2], entraReceipt?: string, targetConfirmation?: string) {
    const previous = form?.profile;
    const reconnect = previous && (connectionRequiresReconnect(previous, connection) || credential.kind !== 'keep' || (sshCredential && sshCredential.kind !== 'keep') || !!entraReceipt);
    if (reconnect && tabs.some(item => item.connectionId === connection.id && (consoles.isBusy(item.id) || tableWrites.current.has(item.id)))) {
      throw new Error('Wait for queries on this connection to finish before changing its connection settings.');
    }
    if (reconnect && tabs.some(item => item.connectionId === connection.id && tableEdits.current.has(item.id))) {
      throw new Error('Apply or discard the pending table edits before changing this connection.');
    }
    if (reconnect) await requireClosedTransactions(connection.id);
    const saved = await ipc.saveProfile(connection, credential, sshCredential, entraReceipt, targetConfirmation);
    if (previous) setCatalogEpoch(epoch => epoch + 1);
    if (reconnect) {
      tabs.filter(item => item.connectionId === saved.id).forEach(item => consoles.forgetSession(item.id));
      setTabs(current => current.map(item => item.connectionId === saved.id ? { ...item, generatedBindings: undefined } : item));
      setTableRevisions(current => ({ ...current, [saved.id]: (current[saved.id] ?? 0) + 1 }));
    }
    setProfiles(current => [...current.filter(item => item.id !== saved.id), saved].sort((a, b) => a.label.localeCompare(b.label)));
    setForm(null);
    if (!form?.profile) {
      if (consoles.isQuerying(tab.id)) createConsole(saved.id);
      else if (tab.preview || tab.table) createConsole(saved.id);
      else assignConnection(saved.id);
    }
  }

  async function requireClosedTransactions(connectionId: string) {
    const statuses = await consoles.liveStatuses(tabs.filter(item => item.connectionId === connectionId).map(item => item.id));
    const open = statuses.some(status => status === 'inTransaction' || status === 'failedTransaction');
    if (open || statuses.includes('unknown') && !window.confirm(t('The transaction state could not be verified. Continue and lose uncommitted work?'))) {
      throw new Error(t('Commit or roll back open transactions before changing this connection.'));
    }
  }

  async function forgetEnterpriseSignIn(connectionId: string) {
    if (tabs.some(item => item.connectionId === connectionId && (consoles.isBusy(item.id) || tableWrites.current.has(item.id)))) {
      throw new Error('Wait for queries on this connection to finish before clearing its sign-in.');
    }
    await requireClosedTransactions(connectionId);
    await ipc.forgetEntraSignIn(connectionId);
    tabs.filter(item => item.connectionId === connectionId).forEach(item => consoles.forgetSession(item.id));
    setCatalogEpoch(epoch => epoch + 1);
  }

  // The Explorer menu is not modal: without this, work started during the awaits would be closed unasked.
  async function removeConnection(connectionId: string) {
    setRemoving(true);
    try { await removeIdleConnection(connectionId); } finally { setRemoving(false); }
  }

  async function removeIdleConnection(connectionId: string) {
    const affected = tabs.filter(item => item.connectionId === connectionId);
    if (affected.some(item => consoles.isBusy(item.id) || tableWrites.current.has(item.id))) {
      throw new Error(t('Wait for queries on this connection to finish before removing it.'));
    }
    if (affected.some(item => tableEdits.current.has(item.id))) {
      throw new Error(t('Apply or discard pending table edits before removing this connection.'));
    }
    await requireClosedTransactions(connectionId);
    await ipc.removeConnection(connectionId);
    consoles.forgetParameters(connectionId);
    // Queries on other connections keep updating tabs while we wait.
    const connected = openTabs.current.filter(item => item.connectionId === connectionId);
    const closed = new Set(connected.filter(item => item.table || item.preview).map(item => item.id));
    connected.forEach(item => consoles.forgetSession(item.id));
    for (const id of closed) void ipc.releaseResult(id).catch(error => setNotice(errorMessage(error)));
    const next = dropTabs(closed, '');
    setTabs(current => current.map(item => item.connectionId === connectionId ? { ...item, connectionId: '', status: undefined } : item));
    setActiveId(current => closed.has(current) ? next[0].id : current);
    if (closed.size) updateSettings(current => ({ ...current, splitTabId: closed.has(current.splitTabId ?? '') ? null : current.splitTabId,
      bookmarks: current.bookmarks.filter(bookmark => !closed.has(bookmark.tabId)) }));
    setProfiles(current => current.filter(item => item.id !== connectionId));
    setCatalogEpoch(epoch => epoch + 1);
    setForm(null);
    // The focused row is gone, so hand the keyboard back to the tree.
    window.requestAnimationFrame(() => document.querySelector<HTMLElement>('.database-tree [role="treeitem"][tabindex="0"]')?.focus());
  }

  const busy = tab.result.status === 'running' || tab.result.status === 'cancelling' || !!tab.runningTool;
  const stoppable = tab.result.status === 'running' || !!tab.openingTool || !!tab.explaining;
  const runReason = tab.table ? t('Open a SQL console to run a statement.') : !ipc.desktopAvailable ? t('Available in the RowQuill desktop app.') : !profile ? strings.connectFirst
    : busy ? strings.runInProgress : !tab.text.trim() ? strings.statementFirst : '';
  const postgresOnly = t('This SQL tool is available for PostgreSQL connections.');
  const canInspect = ipc.desktopAvailable && !tab.table && !tab.preview && !!tab.text.trim();
  const canInspectActivity = ipc.desktopAvailable && profiles.some(item => engineOf(item) !== 'sqlite');
  const diagnostics = inspected?.request.tabId === tab.id && inspected.request.text === tab.text
    && inspected.request.connectionId === profile?.id && inspected.request.engine === engine ? inspected.issues : undefined;
  const actions = new ActionRegistry(settings.keymap);
  actions.register({ id: 'run', group: 'query', labelKey: 'run', shortcut: 'Mod+Enter', isEnabled: () => !runReason, disabledReason: () => runReason, run: () => void consoles.run(tab) });
  const analyzeReason = engine === 'sqlite' ? t('SQLite does not measure query plans.') : runReason || ((tab.preview || tab.readOnly) ? t('EXPLAIN ANALYZE is unavailable in a read-only console.') : '');
  actions.register({ id: 'run-script', group: 'query', labelKey: 'runScript', shortcut: 'Mod+Shift+Enter', isEnabled: () => !runReason && !tab.preview, disabledReason: () => runReason || t('Open a regular SQL console to run a script.'), run: () => void consoles.run(tab, 'script') });
  actions.register({ id: 'explain', group: 'query', labelKey: 'explain', isEnabled: () => !runReason, disabledReason: () => runReason, run: () => void consoles.prepareExplain(tab, 'plan') });
  actions.register({ id: 'analyze', group: 'query', labelKey: 'analyze', isEnabled: () => !analyzeReason, disabledReason: () => analyzeReason, run: () => void consoles.prepareExplain(tab, 'analyze') });
  actions.register({ id: 'stop', group: 'query', labelKey: 'stop', shortcut: 'Mod+Shift+F2', isEnabled: () => stoppable, disabledReason: () => strings.noRun, run: () => consoles.cancel(tab.id) });
  actions.register({ id: 'console', labelKey: 'newConsole', shortcut: 'Mod+T', isEnabled: () => true, run: () => createConsole() });
  actions.register({ id: 'reopen-closed', labelKey: 'reopenClosed', shortcut: 'Mod+Shift+T', isEnabled: () => closedTabs.length > 0 && !reopeningTab.current, run: () => void reopenClosed() });
  actions.register({ id: 'connection', labelKey: 'newConnection', shortcut: 'Mod+Shift+N', isEnabled: () => ipc.desktopAvailable, run: () => setForm({ profile: null }) });
  actions.register({ id: 'open', labelKey: 'openFile', shortcut: 'Mod+O', isEnabled: () => ipc.desktopAvailable, run: () => void openFile() });
  actions.register({ id: 'save', labelKey: 'saveFile', shortcut: 'Mod+S', isEnabled: () => ipc.desktopAvailable && !tab.table, run: () => void saveFile() });
  actions.register({ id: 'theme', group: 'settings', labelKey: 'toggleTheme', isEnabled: () => true, run: toggleTheme });
  actions.register({ id: 'explorer', labelKey: 'toggleExplorer', shortcut: 'Mod+B', isEnabled: () => true, run: () => setExplorerHidden(current => !current) });
  actions.register({ id: 'find-object', labelKey: 'findObject', shortcut: 'Mod+P', isEnabled: () => profiles.length > 0, run: () => { setExplorerHidden(() => false); setSearchSeed(''); setSearchOpen(true); } });
  actions.register({ id: 'schema-tools', group: 'tools', labelKey: 'schemaTools', isEnabled: () => profiles.length > 0, run: () => setSchemaTools({ mode: 'diagram' }) });
  actions.register({ id: 'compare-schemas', group: 'tools', labelKey: 'compareSchemas', isEnabled: () => profiles.length > 0, run: () => setSchemaTools({ mode: 'compare' }) });
  actions.register({ id: 'git-workspace', group: 'tools', labelKey: 'gitWorkspace', shortcut: 'Mod+Alt+G', isEnabled: () => ipc.desktopAvailable, run: () => setOperations('git') });
  actions.register({ id: 'server-activity', group: 'tools', labelKey: 'serverActivity', shortcut: 'Mod+Alt+A', isEnabled: () => canInspectActivity, disabledReason: () => t('Choose PostgreSQL or MySQL to inspect server sessions.'), run: () => setOperations('activity') });
  actions.register({ id: 'cross-source', group: 'tools', labelKey: 'crossSource', shortcut: 'Mod+Alt+J', isEnabled: () => ipc.desktopAvailable && profiles.length >= 2, disabledReason: () => t('Add two connections to join data across sources.'), run: () => setOperations('cross-source') });
  actions.register({ id: 'dashboards', group: 'tools', labelKey: 'dashboards', isEnabled: () => ipc.desktopAvailable, run: () => { setPinRequest(undefined); setOperations('dashboard'); } });
  actions.register({ id: 'database-search', group: 'tools', labelKey: 'databaseSearch', isEnabled: () => ipc.desktopAvailable && profiles.length > 0, run: () => setOperations('search') });
  actions.register({ id: 'backup-restore', group: 'tools', labelKey: 'backupRestore', isEnabled: () => ipc.desktopAvailable && profiles.length > 0, run: () => setOperations('backup') });
  actions.register({ id: 'users-roles', group: 'tools', labelKey: 'usersRoles', isEnabled: () => ipc.desktopAvailable && profiles.length > 0, run: () => setOperations('roles') });
  actions.register({ id: 'data-generator', group: 'tools', labelKey: 'dataGenerator', isEnabled: () => ipc.desktopAvailable && tab.table?.kind === 'table',
    run: () => { if (tab.table) setManagementTable({ kind: 'generate', object: tab.table }); } });
  actions.register({ id: 'data-transfer', group: 'tools', labelKey: 'dataTransfer', isEnabled: () => ipc.desktopAvailable && tab.table?.kind === 'table',
    run: () => { if (tab.table) setManagementTable({ kind: 'transfer', object: tab.table }); } });
  actions.register({ id: 'history', group: 'history', labelKey: 'history', shortcut: isMac() ? 'Mod+Shift+H' : 'Mod+Alt+H', isEnabled: () => ipc.desktopAvailable, run: () => setHistoryOpen(true) });
  actions.register({ id: 'local-audit', group: 'history', labelKey: 'auditLog', isEnabled: () => ipc.desktopAvailable, run: () => setAuditOpen(true) });
  actions.register({ id: 'connection-safety', group: 'settings', labelKey: 'connectionSafety', isEnabled: () => ipc.desktopAvailable && !!profile,
    run: () => { if (profile) setSafetyConnection(profile.id); } });
  actions.register({ id: 'format', group: 'sql', labelKey: 'format', shortcut: 'Mod+Alt+L', isEnabled: () => postgresTools && ipc.desktopAvailable && !tab.table && !tab.preview && !!tab.text.trim(), disabledReason: () => !postgresTools ? postgresOnly : '', run: () => void formatDocument() });
  actions.register({ id: 'inspect-sql', group: 'sql', labelKey: 'inspectSql', shortcut: 'Alt+Enter', isEnabled: () => canInspect, run: () => openIde('inspect') });
  actions.register({ id: 'rename-sql', group: 'sql', labelKey: 'renameSql', shortcut: 'Mod+Alt+R', isEnabled: () => canInspect && postgresTools, disabledReason: () => !postgresTools ? postgresOnly : '', run: () => openIde('rename') });
  actions.register({ id: 'snippets', group: 'sql', labelKey: 'snippets', isEnabled: () => true, run: () => setSnippetsOpen(true) });
  actions.register({ id: 'bookmark', group: 'sql', labelKey: 'bookmark', shortcut: 'Mod+Alt+B', isEnabled: () => !tab.table, run: bookmark });
  actions.register({ id: 'usages', group: 'sql', labelKey: 'usages', shortcut: 'Mod+Shift+F', isEnabled: () => !tab.table, run: () => setUsages(tokenAtCaret()) });
  actions.register({ id: 'jump-object', group: 'sql', labelKey: 'jumpObject', shortcut: 'F12', isEnabled: () => !!profile && !tab.table, run: () => { setExplorerHidden(() => false); setSearchSeed(tokenAtCaret().replaceAll('"', '')); setSearchOpen(true); } });
  actions.register({ id: 'keymap', group: 'settings', labelKey: 'keymap', isEnabled: () => true, run: () => setKeymapOpen(true) });
  actions.register({ id: 'help', group: 'settings', labelKey: 'help', shortcut: 'F1', isEnabled: () => true, run: () => setHelpOpen(true) });
  actions.register({ id: 'split', labelKey: 'split', isEnabled: () => !tab.table, run: toggleSplit });
  actions.register({ id: 'language', labelKey: 'changeLanguage', group: 'settings', isEnabled: () => true, run: () => {
    const picker = localePicker.current;
    const menu = picker?.closest('details');
    if (menu) menu.open = true;
    picker?.focus();
  } });
  actions.register({ id: 'templates', group: 'sql', labelKey: 'templates', isEnabled: () => ipc.desktopAvailable, run: () => setTemplatesOpen({}) });
  for (const item of templates) {
    actions.register({ id: 'template-' + item.id, group: 'snippets', labelKey: 'templates',
      label: t('Template') + ' · ' + item.name, shortcut: item.shortcut ?? undefined, keywords: item.group + ' ' + item.sql,
      isEnabled: () => !item.engine || item.engine === engine, run: () => setTemplatesOpen({ initial: item.id }) });
  }
  const keymapActions = actions.list().map(action => ({ ...action, shortcut: action.defaultShortcut }));
  const shortcut = (id: string) => shortcutLabel(actions.shortcutFor(id));
  for (const item of settings.snippets) actions.register({ id: `snippet-${item.id}`, group: 'snippets', labelKey: 'snippets', label: `${t('Snippet')} · ${item.title}`, keywords: item.sql, isEnabled: () => true, run: () => createConsole(tab.connectionId, item.title, item.sql) });
  for (const item of paletteHistory) actions.register({ id: `history-${item.id}`, group: 'history', labelKey: 'history', label: `${t('History')} · ${item.sql.trim().replace(/\s+/g, ' ').slice(0, 85)}`, keywords: `${item.connectionLabel} ${item.sql}`, isEnabled: () => true, run: () => openHistory(item) });

  preferences.favorites.forEach((object, index) => {
    const source = profiles.find(item => item.id === object.connectionId && item.database === object.database);
    if (!source) return;
    const name = qualifiedName(object, engineOf(source));
    actions.register({ id: 'favorite-' + index, group: 'workspace', labelKey: 'findObject', label: t('Favorite') + ' · ' + name,
      keywords: source.label + ' ' + object.name, isEnabled: () => true, run: () => void openFavorite(object) });
  });
  const visibleBookmarks = settings.bookmarks.filter(mark => !protectedBookmarks.has(mark.tabId));
  visibleBookmarks.forEach((mark, index) => {
    actions.register({ id: 'saved-bookmark-' + index, group: 'snippets', labelKey: 'bookmark', label: t('SQL bookmark') + ' · ' + mark.label,
      isEnabled: () => tabs.some(item => item.id === mark.tabId), run: () => jump(mark) });
  });

  function openHistory(item: HistoryItem) {
    const connectionId = profiles.some(profile => profile.id === item.connectionId) ? item.connectionId : '';
    const draft = { ...newTab(`Console ${++tabCounter.current}`, connectionId, item.sql), savedText: '' };
    setTabs(current => [...current, draft]);
    setActiveId(draft.id);
    setHistoryOpen(false);
  }

  function menuActions(ids: string[]) {
    return ids.map(id => {
      const action = actions.list().find(item => item.id === id);
      return action && <button key={id} type="button" disabled={!action.isEnabled()} onClick={action.run}>
        {strings[action.labelKey]} {action.shortcut && <kbd>{shortcutLabel(action.shortcut)}</kbd>}
      </button>;
    });
  }

  const split = settings.splitTabId && tabs.find(item => item.id === settings.splitTabId && item.id !== tab.id && !item.table);
  const usageMatches = usages?.trim() ? tabs.flatMap(item => {
    const matcher = new RegExp(usages.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'), 'giu');
    const matches: Bookmark[] = [];
    for (const match of item.text.matchAll(matcher)) {
      matches.push({ tabId: item.id, label: `${item.title} · ${t('Line')} ${item.text.slice(0, match.index).split('\n').length}`, selection: { anchorUtf16: match.index, focusUtf16: match.index + match[0].length } });
      if (matches.length === 20) break;
    }
    return matches;
  }) : [];

  if (!ready) return <div className="workspace-loading" role="status">{t('Opening RowQuill workspace…')}</div>;
  return <LocaleContext.Provider value={locale}>
    <WorkspaceShell activeTabId={tab.id} environment={profile?.environment} ink={inkState(tab)} actions={actions} explorerHidden={layout.explorerHidden} layout={layout} onLayout={dimensions => setLayout(current => ({ ...current, ...dimensions }))}
      onPalette={() => { if (ipc.desktopAvailable) void ipc.listHistory().then(page => setPaletteHistory(page.items)).catch(() => {}); }}
      context={<span className="context-label" title={profile ? engine === 'sqlite' ? profile.sqlitePath : `${profile.host}:${profile.port}` : undefined}><span className={`connection-dot ${profile?.environment ?? 'unassigned'}`} />{profile ? t(environmentLabels[profile.environment]) : t('No connection')}{profile?.ssh && <small>SSH</small>}
        {ipc.desktopAvailable && profile?.environment === 'production' && <ProductionLock key={profile.id} connectionId={profile.id} onOpen={() => setSafetyConnection(profile.id)} />}
      </span>}
      controls={<>
        <Menu label={t('Tools')} title={t('Tools')}>{menuActions(['git-workspace', 'server-activity', 'cross-source', 'schema-tools', 'compare-schemas', 'local-audit', 'dashboards', 'database-search', 'data-generator', 'data-transfer', 'backup-restore', 'users-roles'])}</Menu>
        <button className="icon-button" disabled={!ipc.desktopAvailable} onClick={() => setHistoryOpen(true)} aria-label={strings.history} title={`${strings.history} (${shortcut('history')})`}><Clock3 size={16} /></button>
        <button className="icon-button" onClick={() => setExplorerHidden(current => !current)} aria-label={strings.toggleExplorer} title={`${strings.toggleExplorer} (${shortcut('explorer')})`}><PanelLeft size={16} /></button>
        <Menu label={t('Settings')} title={t('Settings')}>
          <select ref={localePicker} className="locale-picker" aria-label={t('Interface language')} value={locale}
            onChange={event => {
              const locale = event.target.value as Locale;
              updateSettings(current => ({ ...current, locale }));
            }}>
            <option value="en-US">English</option><option value="vi-VN">Tiếng Việt</option>
          </select>
          {menuActions(['connection-safety', 'theme', 'keymap', 'help'])}
        </Menu>
      </>}
      explorer={<Explorer key={catalogEpoch} profiles={profiles} activeId={profile?.id} searchOpen={searchOpen} initialSearch={searchSeed} searchShortcut={shortcut('find-object')}
        {...explorerActions} favorites={preferences.favorites} missingFavorites={missingFavorites} onDebug={ipc.desktopAvailable ? onDebug : undefined} />}
      tabs={<div className="tabbar"><div role="tablist" aria-label={t('SQL consoles')} className="console-tabs" onKeyDown={event => {
        if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return;
        const index = tabs.findIndex(item => item.id === tab.id);
        const next = tabs[(index + (event.key === 'ArrowLeft' ? -1 : 1) + tabs.length) % tabs.length];
        event.preventDefault(); setActiveId(next.id); document.getElementById(`tab-${next.id}`)?.focus();
      }}>{tabs.map(item => <div className={`tab-container${item.id === tab.id ? ' active' : ''}`} key={item.id}>
        <button type="button" role="tab" tabIndex={item.id === tab.id ? 0 : -1} aria-selected={item.id === tab.id} id={`tab-${item.id}`} onClick={() => setActiveId(item.id)} title={item.path || item.title}>{item.table ? <Table2 size={15} /> : <FileCode2 size={15} />}<span>{item.title}</span>{(item.text !== item.savedText || dirtyTables.includes(item.id)) && <span className="dirty-dot" aria-label={t('Unsaved changes')} />}{item.restored && <Clock3 className="restored-tab" size={12} aria-label={t('Restored tab')} />}{consoles.warningTabs.some(warning => warning.id === item.id) && <Clock3 className="transaction-badge" size={14} aria-label={t('Idle transaction')} />}</button>
        <button className="icon-button close-tab" aria-label={`${t('Close')} ${item.title}`} title={`${t('Close')} ${item.title}`} onClick={() => closeTab(item)}><X size={13} /></button>
      </div>)}<TabInk activeId={tab.id} /></div><button className="icon-button add-tab" aria-label={strings.newConsole} title={`${strings.newConsole} (${shortcut('console')})`} onClick={() => createConsole()}><Plus size={16} /></button></div>}
      toolbar={<>{!tab.table && <div className="runbar"><button className="primary-button" title={runReason || `${strings.run} (${shortcut('run')})`} disabled={!!runReason} onClick={() => void consoles.run(tab)}><Play size={14} fill="currentColor" />{t('Run')} <kbd>{shortcut('run')}</kbd></button><button className="quiet-button stop-button" aria-label={strings.stop} title={`${strings.stop} (${shortcut('stop')})`} disabled={!stoppable} onClick={() => consoles.cancel(tab.id)}><Square size={14} aria-hidden="true" />{t('Cancel')}</button>
        <div className="run-divider" /><Database size={15} className="toolbar-db" /><select className="profile-select" aria-label={t('Console connection')} value={tab.connectionId} disabled={busy || !profiles.length || tab.preview} onChange={event => assignConnection(event.target.value)}><option value="">{t('Select connection')}</option>{profiles.map(item => <option key={item.id} value={item.id}>{item.label} / {item.database}</option>)}</select>{tab.preview && <span className="preview-label">{t('Read-only preview')}</span>}
        {!tab.preview && <button type="button" className="quiet-button console-read-only" aria-pressed={!!tab.readOnly} aria-label={t('Read-only console')} title={t('Read-only console')} disabled={busy} onClick={toggleConsoleReadOnly}><Shield size={14} /><span>{t('Read only')}</span></button>}
        {postgresTools && !tab.preview && !tab.readOnly && <TransactionControls status={tab.status ?? 'disconnected'} hasSession={consoles.hasSession(tab.id)} disabled={!profile || busy} onAction={action => void consoles.transaction(tab, action)} />}
        <Menu label={t('SQL tools')}>
          <button disabled={!!runReason || tab.preview} onClick={() => void consoles.run(tab, 'script')}>{t('Run entire script')} <kbd>{shortcut('run-script')}</kbd></button>
          <button disabled={!!runReason || tab.preview || tab.readOnly} onClick={() => void consoles.run(tab, 'statement', { previewRequested: true })}>{t('Preview write impact…')}</button>
          <button disabled={!!runReason} onClick={() => void consoles.prepareExplain(tab, 'plan')}>{t('Explain')}</button>
          <button disabled={!!analyzeReason} title={analyzeReason || undefined} onClick={() => void consoles.prepareExplain(tab, 'analyze')}>{t('Explain analyze…')}</button>
          <button disabled={!canInspect} onClick={() => openIde('inspect')}>{strings.inspectSql} <kbd>{(settings.keymap['inspect-sql'] ?? 'Alt+Enter').replaceAll('+', ' ')}</kbd></button>
          {postgresTools && <button disabled={!canInspect} onClick={() => openIde('rename')}>{strings.renameSql} <kbd>{shortcut('rename-sql')}</kbd></button>}
        </Menu>{tab.queryDeadline && <QueryCountdown key={tab.queryDeadline.runId} atMs={tab.queryDeadline.atMs} seconds={tab.queryDeadline.seconds} />}<div className="run-spacer" />
        <button className="icon-button" disabled={!ipc.desktopAvailable} aria-label={strings.openFile} title={`${strings.openFile} (${shortcut('open')})`} onClick={() => void openFile()}><FolderOpen size={17} /></button><button className="icon-button" disabled={!ipc.desktopAvailable} aria-label={strings.saveFile} title={`${strings.saveFile} (${shortcut('save')})`} onClick={() => void saveFile()}><Save size={16} /></button></div>}
        {tab.transaction && <TransactionTimeline key={tab.transaction.sessionId} events={tab.transaction.events} />}
        {consoles.warningTabs.map(item => <div key={item.transaction!.sessionId} className="idle-transaction-notice" role="alert">
          <CircleAlert size={15} aria-hidden="true" />
          <span>{t('An idle transaction needs attention in {tab}.').replace('{tab}', () => item.title)}</span>
          <button className="quiet-button" type="button" onClick={() => setActiveId(item.id)}>{t('Return to console')}</button>
          {item.transaction?.snoozeUntilMs === undefined && <button className="quiet-button" type="button" onClick={() => consoles.snoozeIdle(item.id)}>{t('Snooze once')}</button>}
        </div>)}
        {notice && <div className="workspace-notice" role="alert"><CircleAlert size={15} />{notice}<button className="icon-button" aria-label={t('Dismiss notice')} onClick={() => setNotice('')}><X size={14} /></button></div>}</>}
      editor={<Suspense fallback={<div className="editor-loading" role="status" aria-label={t('Loading SQL editor…')}><i aria-hidden="true" /><i aria-hidden="true" /><i aria-hidden="true" /></div>}><SplitWorkspace primary={<SqlEditor tabId={tab.id} tabIds={tabs.map(item => item.id)} text={tab.text} theme={theme} language={engine === 'mysql' ? 'mysql' : 'sql'} engine={engine} connectionId={profile?.id} readOnly={tab.preview} diagnostics={diagnostics} tools catalogEpoch={catalogEpoch}
        span={highlight?.tabId === tab.id ? highlight.span : undefined} issue={tab.issue} selection={tab.selection}
        onEdit={(id, text) => changeTab(id, item => ({ ...item, text, issue: undefined, restored: false }))}
        onSelection={(id, selection) => changeTab(id, item => ({ ...item, selection }))} />} companion={split ? {
          title: split.title, activate: () => { updateSettings(current => ({ ...current, splitTabId: tab.id })); setActiveId(split.id); },
          close: () => updateSettings(current => ({ ...current, splitTabId: null })),
          editor: <SqlEditor tabId={split.id} tabIds={[split.id]} text={split.text} theme={theme} language={engineOf(profiles.find(item => item.id === split.connectionId)) === 'mysql' ? 'mysql' : 'sql'} selection={split.selection} readOnly onEdit={() => {}} onSelection={() => {}} />,
        } : undefined} /></Suspense>}
      results={<div className="refresh-results">
        {ipc.desktopAvailable && profile && !tab.table && <ConsoleRefresh
          scope={JSON.stringify([tab.id, profile, tab.text, tab.selection, refreshVersions[profile.id]])}
          enabled={!operations && !busy && !!tab.text.trim()} production={profile.environment === 'production'}
          hasResult={tab.result.status === 'succeeded' && tab.result.columns.length > 0}
          resolve={() => consoles.resolveRefresh(tab)} publish={(source, runId, result) => consoles.publishRefresh(tab, source, runId, result)} />}
        <ResultsPreview key={`${tab.id}:${tab.resultId ? tab.resultView : ''}`} result={tab.result} entrances={rowEntrances.current}
        welcome={profilesLoaded && !profiles.length ? <Welcome onPick={engine => setForm({ profile: null, engine })} /> : undefined}
        pinned={tab.pinned} onPin={pinned => changeTab(tab.id, item => ({ ...item, pinned, comparing: false }))}
        formatScope={profile ? { profileId: profile.id, source: 'console:' + tab.id } : undefined}
        onPinDashboard={ipc.desktopAvailable && tab.resultQuery?.profileId === profile?.id ? view => {
          if (!tab.resultQuery || !profile) return;
          setPinRequest({ name: tab.title, ...tab.resultQuery, view });
          setOperations('dashboard');
        } : undefined}
        comparing={tab.comparing} onComparing={comparing => changeTab(tab.id, item => ({ ...item, comparing }))}
        runShortcut={shortcut('run')} source={tab.resultSource} runId={tab.resultId} plan={tab.plan} planSource={tab.planSource} editorSql={tab.text}
        onIndexDraft={(connectionId, title, sql) => createConsole(connectionId, title, sql)} engine={engine} density={layout.density} onDensity={density => setLayout(current => ({ ...current, density }))} />
      </div>}
      dataActive={!!tab.table} dataTabs={tabs.filter(item => item.table).map(item => <div key={`${item.id}:${tableRevisions[item.connectionId] ?? 0}`} className="data-tab-panel" tabIndex={-1} hidden={item.id !== tab.id} onFocus={event => {
        if (event.target === event.currentTarget) event.currentTarget.querySelector<HTMLElement>('[role="grid"]')?.focus();
      }}><TableTab object={item.table!} referenceFilters={item.referenceFilters} onFollow={openTable} onReferenceEnd={() => changeTab(item.id, current => ({ ...current, referenceFilters: undefined }))} engine={engineOf(profiles.find(value => value.id === item.connectionId))} density={layout.density} onDensity={density => setLayout(current => ({ ...current, density }))} locked={profiles.find(value => value.id === item.connectionId)?.gridReadOnly}
        onGenerate={(object, row) => setGenerate({ object, row })}
        pinnedColumns={preferences.pins.find(pin => objectKey(pin.object) === objectKey(item.table!))?.columns}
        onPinColumns={columns => {
          const expected = profiles.find(value => value.id === item.connectionId);
          if (expected) changeGridPreferences(() => ipc.saveGridPins({ object: item.table!, columns }, expected));
        }}
        onDirty={dirty => markTableDirty(item.id, dirty)} onApplying={pending => { if (pending) tableWrites.current.add(item.id); else tableWrites.current.delete(item.id); }} /></div>)}
      status={<><span>{tab.status === 'disconnected' && !tab.closedByCancel
        ? <CircleAlert className="session-warning" size={14} aria-hidden="true" />
        : <span className={`connection-dot ${consoles.hasSession(tab.id) ? 'local' : 'unassigned'}`} />}{t((tab.status === 'unknown' || tab.status === 'idle') && engine === 'mysql' && consoles.hasSession(tab.id) ? 'Console session open' : tab.status ? sessionLabels[tab.status] : consoles.hasSession(tab.id) ? sessionLabels.idle : 'No active session')}{profile && <> <span className="status-separator">/</span> {profile.database}</>}</span><span>{profile ? engineNames[engine] : 'SQL'} <span className="status-separator">/</span> UTF-8 <span className="status-separator">/</span> <kbd>F6</kbd> {t('Switch panel')}</span></>}
    />
    {form && <ConnectionDialog profile={form.profile} initialEngine={form.engine} credentialStorage={credentialStorage} onClose={() => setForm(null)} onSave={saveConnection} onSafety={setSafetyConnection} onTest={ipc.testConnection} onOpenCa={ipc.openCaFile} onChooseSsh={ipc.chooseSshFile} onChooseSqlite={ipc.chooseSqliteFile} onForgetEntra={forgetEnterpriseSignIn} onRemove={removeConnection} />}
    {safetyProfile && <SafetySettingsDialog key={safetyProfile.id} profile={safetyProfile} onClose={() => setSafetyConnection(undefined)} onReleased={data => showReleased(safetyProfile.id, data)} onSaved={settings => {
      consoles.setIdleMinutes(safetyProfile.id, settings.idleMinutes);
      consoles.invalidateReview(safetyProfile.id);
      setRefreshVersions(current => ({ ...current, [safetyProfile.id]: (current[safetyProfile.id] ?? 0) + 1 }));
      setSafetyConnection(undefined);
    }} />}
    {auditOpen && <AuditPanel profiles={profiles} onClose={() => setAuditOpen(false)} />}
    {removing && <TableDialog title="Removing connection" busy onClose={() => {}}
      // Chromium closes a dialog on a repeated Escape even when cancel is prevented.
      onKeyDown={event => { if (event.key === 'Escape') event.preventDefault(); }}>
      <div className="table-dialog-content"><p role="status" tabIndex={-1} data-autofocus>{t('RowQuill accepts input again when this finishes.')}</p></div>
    </TableDialog>}
    {consoles.parameterPrompt && <QueryParametersDialog {...consoles.parameterPrompt} onClose={() => consoles.finishParameters(null)} onApply={consoles.finishParameters} />}
    {consoles.reviewPrompt && <ImpactPreview key={consoles.reviewPrompt.review.reviewId} {...consoles.reviewPrompt}
      onClose={() => consoles.finishReview(false)} onConfirm={() => consoles.finishReview(true)} />}
    {historyOpen && <HistoryPanel profiles={profiles} initialConnection={profile?.id} onClose={() => setHistoryOpen(false)} onOpen={openHistory} />}
    {details && <ObjectDetails object={details} engine={engineOf(profiles.find(item => item.id === details.connectionId))} close={() => setDetails(undefined)} follow={setDetails} onDebug={ipc.desktopAvailable ? openDebugger : undefined} />}
    {generate && <GenerateSql request={generate} close={() => setGenerate(undefined)} draft={(sql, bindings) => {
      createConsole(generate.object.connectionId, t('SQL draft') + ' · ' + generate.object.name, sql, undefined, bindings ?? {});
      setGenerate(undefined);
    }} />}
    {debuggerPanel && <PlpgsqlDebugger key={debuggerPanel.id} object={debuggerPanel.object} workspaceId={debuggerPanel.id} onClose={closeDebugger} />}
    {schemaTools && <SchemaTools initialMode={schemaTools.mode} initial={schemaTools.initial} activeProfile={profile?.id} profiles={profiles}
      onClose={() => setSchemaTools(undefined)} onOpen={object => { setSchemaTools(undefined); openTable(object); }}
      onDetails={object => { setSchemaTools(undefined); setDetails(object); }}
      onDraft={(scope, sql, options) => { setSchemaTools(undefined); createConsole(scope.connectionId, options?.title ?? `Migration · ${scope.name}`, sql, undefined, options?.bindings); }} />}
    {dataTools && <DataTools mode={dataTools.mode} object={dataTools.object} profiles={profiles}
      onClose={() => setDataTools(undefined)} onBusy={value => { dataToolBusy.current = value; }} />}
    {operations === 'git' && <GitWorkspace selection={gitSelection} onSelect={setGitSelection} onOpen={openGitFile} onClose={() => setOperations(undefined)} />}
    {operations === 'activity' && <ServerActivity profiles={profiles} activeId={profile?.id} onClose={() => setOperations(undefined)} />}
    {operations === 'search' && <DatabaseSearch profiles={profiles} activeId={profile?.id} onClose={() => setOperations(undefined)}
      onOpen={(object, filters) => { setOperations(undefined); openTable(object, filters); }} />}
    {operations === 'backup' && <BackupRestore profiles={profiles} activeId={profile?.id} onClose={() => setOperations(undefined)} />}
    {operations === 'roles' && <Roles profiles={profiles} activeId={profile?.id} onClose={() => setOperations(undefined)} onDraft={(id, sql) => {
      setOperations(undefined); createConsole(id, t('Permission SQL draft'), sql);
    }} />}
    {managementTable?.kind === 'generate' && <Generator object={managementTable.object} profiles={profiles} onClose={() => setManagementTable(undefined)} />}
    {managementTable?.kind === 'transfer' && <Transfer object={managementTable.object} profiles={profiles} onClose={() => setManagementTable(undefined)} />}
    {operations === 'cross-source' && <CrossSource profiles={profiles} activeId={profile?.id} density={layout.density} onDensity={density => setLayout(current => ({ ...current, density }))} onClose={() => setOperations(undefined)} />}
    {operations === 'dashboard' && <Suspense fallback={<p role="status">{t('Loading dashboards…')}</p>}>
      <Dashboard profiles={profiles} policyVersions={refreshVersions} pin={pinRequest} onClose={() => { setPinRequest(undefined); setOperations(undefined); }} />
    </Suspense>}
    {ide && <SqlIdeDialog request={ide} onClose={() => setIde(undefined)}
      onInspect={report => setInspected({ request: ide, issues: report.issues })}
      onApply={edits => applyIdeEdits(ide, edits)}
      onJump={(start, end) => { setIde(undefined); jump({ tabId: ide.tabId, label: '', selection: { anchorUtf16: start, focusUtf16: end } }); }} />}
    {keymapOpen && settingsReady && <KeymapSettings actions={keymapActions} overrides={settings.keymap} onClose={() => setKeymapOpen(false)} onApply={keymap => { updateSettings(current => ({ ...current, keymap })); setKeymapOpen(false); }} />}
    {helpOpen && <HelpPanel actions={actions.list()} onClose={() => setHelpOpen(false)} />}
    {templatesOpen && <TemplateLibrary templates={templates} initial={templatesOpen.initial} sql={selectedSql(tab) || tab.text} engine={engine}
      profile={profile} close={() => setTemplatesOpen(undefined)} mutate={mutateTemplates}
      conflict={(id, key) => shortcutConflict('template-' + id, key, keymapActions, settings.keymap)}
      insert={!tab.table && !tab.preview && !busy ? text => {
        const { anchorUtf16, focusUtf16 } = tab.selection;
        const start = Math.min(anchorUtf16, focusUtf16);
        const end = Math.max(anchorUtf16, focusUtf16);
        const offset = start + text.length;
        changeTab(tab.id, current => ({ ...current, text: current.text.slice(0, start) + text + current.text.slice(end),
          selection: { anchorUtf16: offset, focusUtf16: offset } }));
        setTemplatesOpen(undefined);
      } : undefined}
      open={(name, text) => { createConsole(tab.connectionId, name, text); setTemplatesOpen(undefined); }} />}
    {snippetsOpen && <SnippetsPanel sql={selectedSql(tab) || tab.text} snippets={settings.snippets} bookmarks={visibleBookmarks} close={() => setSnippetsOpen(false)}
      openTemplates={ipc.desktopAvailable ? () => { setSnippetsOpen(false); setTemplatesOpen({}); } : undefined}
      save={(title, sql) => {
        const snippet = { id: crypto.randomUUID(), title, sql };
        updateSettings(current => ({ ...current, snippets: [...current.snippets, snippet] }));
      }}
      remove={id => updateSettings(current => ({ ...current, snippets: current.snippets.filter(item => item.id !== id) }))}
      open={item => { createConsole(tab.connectionId, item.title, item.sql); setSnippetsOpen(false); }} jump={jump}
      removeBookmark={mark => updateSettings(current => ({ ...current, bookmarks: current.bookmarks.filter(item => item !== mark) }))} />}
    {usages !== undefined && <TableDialog title="Find usages in workspace" onClose={() => setUsages(undefined)}>
      <div className="table-dialog-content productivity-list"><input aria-label={t('Find SQL text')} placeholder={t('SQL text in open tabs')} data-autofocus value={usages} onChange={event => setUsages(event.target.value)} />
        {usageMatches.length ? usageMatches.map(item => <button key={`${item.tabId}:${item.selection.focusUtf16}`} className="quiet-button" onClick={() => jump(item)}>{item.label}</button>) : <p>{t('No matches in open tabs.')}</p>}
      </div>
    </TableDialog>}
    {consoles.explainPrompt && <ExplainConfirmation sql={consoles.explainPrompt.sql} onCancel={() => consoles.finishExplainPrompt(false)} onConfirm={() => consoles.finishExplainPrompt(true)} />}
  </LocaleContext.Provider>;
}
