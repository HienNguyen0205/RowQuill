import type { AppError, AuditFilter, AuditItem, ColumnRule, Environment, SafetySettings, SafetyStatus, SessionStatus, TableBrowseRequest, TargetAction, TxEvent, ViewRuleScope, ViewRules } from '../../src/ipc/contracts';
import type { HistoryFilter, HistoryItem, NewPlan, SqlDiagnostic } from '../../src/ipc/contracts';
import type { Page } from '@playwright/test';

/** Fakes time. Monaco reads back the measures it just recorded, which Playwright's clock drops. */
export async function installClock(page: Page) {
  await page.clock.install();
  await page.addInitScript(() => {
    const measure = performance.measure.bind(performance);
    const entries = new Map<string, PerformanceMeasure>();
    performance.measure = (name, start, end) => {
      const entry = measure(name, start, end);
      entries.set(name, entry);
      return entry;
    };
    performance.getEntriesByName = name => {
      const entry = entries.get(name);
      return entry ? [entry] : [];
    };
  });
}

export async function mountFixture(page: Page, options: { large?: boolean; empty?: boolean; failScript?: boolean; dataTools?: boolean; crossSource?: boolean; entraTransaction?: boolean; debuggerFixture?: boolean; slowExport?: boolean; holdRemoval?: boolean; holdQuery?: boolean; ignoreCancel?: boolean; environment?: Environment; extraLocal?: boolean; holdProfiles?: boolean; multipleResults?: boolean; failRestore?: boolean; holdSettings?: boolean; debuggerFailure?: boolean; holdSession?: boolean; tableCount?: number; maskedResult?: boolean; safetyFixture?: boolean; analysisRows?: { columns: string[]; rows: (string | null)[][]; truncated?: boolean } } = {}) {
  await page.addInitScript(({ large, empty, failScript, dataTools, crossSource, entraTransaction, debuggerFixture, slowExport, holdRemoval, holdQuery, ignoreCancel, environment, extraLocal, holdProfiles, multipleResults, failRestore, holdSettings, debuggerFailure, holdSession, tableCount, maskedResult, safetyFixture, analysisRows }) => {
    const id = '0b553091-a991-4c12-9a0a-5101cd730f88';
    const example = { id, label: 'Local PostgreSQL', host: 'localhost', user: 'postgres', database: 'postgres', port: 5432, environment: environment ?? 'local', tls: { mode: 'verifyFull' }, saveHistory: true };
    const database = { connectionId: id, database: 'postgres', name: 'postgres', kind: 'database' };
    const schema = { ...database, name: 'public', kind: 'schema', schema: 'public' };
    const table = { ...schema, name: 'orders', kind: 'table' };
    const customers = { ...table, name: 'customers' };
    const routine = { ...schema, name: 'apply_value', kind: 'function', dataType: 'IN n integer' };
    const column = { ...table, name: 'customer', kind: 'column', relation: 'orders', dataType: 'text' };
    const tableColumns = [
      { name: 'n', dataType: 'bigint', typeOid: 20, inputType: 'int8', editable: true, nullable: false, hasDefault: false },
      { name: 'customer', dataType: 'text', typeOid: 25, inputType: 'text', editable: true, nullable: true, hasDefault: false },
    ];
    let customer = 'Sài Gòn';
    const tableEdits: unknown[] = [];
    const tableRequests: TableBrowseRequest[] = [];
    let generation = 0;
    const loaded = new Set<string>();
    let callbackId = 0;
    let historyId = 0;
    const callbacks = new Map<number, (payload: unknown) => void>();
    const events = new Map<string, number>();
    const pending = new Map<string, () => void>();
    const exports: unknown[] = [];
    const workbookExports: unknown[] = [];
    const cancelWorkbooks = new Map<string, () => void>();
    const textExports: unknown[] = [];
    const tableExports: unknown[] = [];
    const diagramExports: unknown[] = [];
    const diagramLayouts = new Map<string, unknown>();
    const queryDesigns = new Map<string, unknown>();
    let cancelExport: (() => void) | undefined;
    let stopExplain: (() => void) | undefined;
    const history: HistoryItem[] = [];
    let releaseRemoval: (() => void) | undefined;
    const plans: (NewPlan & { id: number; createdAt: number })[] = [];
    let nextPlan = 1;
    const sessionEngines = new Map<string, string>();
    const sessionConnections = new Map<string, string>();
    const staleSessions = new Set<string>();
    const refresh = { rows: [['1', 'Hanoi'], ['2', 'Hue']] as string[][], failing: [] as string[], hold: false };
    const refreshing = new Map<string, { finish(): void; cancel(): void }>();
    const refreshSources: unknown[] = [];
    let mostRefreshes = 0;
    const sessionStatuses = new Map<string, SessionStatus>();
    const engineCalls: string[] = [];
    const invocations: string[] = [];
    const openedReadOnly: boolean[] = [];
    const queryRequests: { sql: string; reviewId?: string; parameters?: unknown }[] = [];
    const writeReviews = new Map<string, { scope: string; expiry: number }>();
    let reviewLifetime = 60_000;
    let physicalIdentity = true;
    let targetRevision = 0;
    let targetReplaced = false;
    let trusted = false;
    let probeId: string | null = null;
    let leaseExpiry = 0;
    let auditEvents: AuditItem[] = [];
    let auditId = 0;
    const safetyPolicies = new Map<string, SafetySettings>();
    const exportedAudits: AuditItem[][] = [];
    const policy = (connectionId: string): SafetySettings => safetyPolicies.get(connectionId) ?? {
      auditEnabled: false, idleMinutes: 5, masking: null,
      affectedRowsLimit: profiles.find((item: typeof example) => item.id === connectionId)?.environment === 'production' ? 100 : null,
    };
    const safetyView = (): SafetyStatus => ({
      trust: targetReplaced && trusted ? 'changed' : trusted ? physicalIdentity ? 'verified' : 'limited' : 'unverified',
      changes: targetReplaced && trusted ? ['identity'] : [],
      physicalIdentity, probeId, revision: targetRevision, sharedProfiles: [], reviewRequired: !!localStorage.getItem('rowquill.fixture.hidden'),
      remainingMs: Math.max(0, leaseExpiry - performance.now()),
    });
    function auditItems(filter: AuditFilter) {
      return auditEvents.filter(item => (!filter.profileId || item.profileId === filter.profileId)
        && (!filter.operation || item.operation === filter.operation) && (!filter.outcome || item.outcome === filter.outcome)
        && (filter.from === undefined || item.occurredAt >= filter.from) && (filter.until === undefined || item.occurredAt < filter.until)
        && (filter.before === undefined || item.id < filter.before));
    }
    function logWrite(connectionId: string, outcome: AuditItem['outcome']) {
      if (!policy(connectionId).auditEnabled) return;
      auditEvents.unshift({ id: ++auditId, operationId: crypto.randomUUID(), profileId: connectionId,
        occurredAt: Date.now(), engine: 'postgres', operation: 'sql', outcome, reviewed: outcome === 'succeeded', durationMs: 1, affectedRows: outcome === 'succeeded' ? '1' : null });
    }
    const debugRuns = new Map<string, (message: unknown) => void>();
    const debugVariables = [{ name: 'total', dataType: 'integer', declarationLine: 2, value: '8', truncated: false }];
    const entraFlows = new Map<string, { finish(value: unknown): void; cancel(): void }>();
    const git = {
      repositoryId: 'selected-repo', root: 'C:\\fixtures\\sql', branch: 'main', truncated: false, files: [
        { path: 'reports/orders.sql', staged: 'modified', working: 'modified', conflicted: false },
        { path: 'scratch.sql', staged: null, working: 'untracked', conflicted: false },
      ],
    };
    let externallyStaged = false;
    let activityUnavailable = false;
    let debuggerCloseUnavailable = false;
    let saveUnavailable = false;
    type FinishOptions = { error?: AppError; sessionClosed?: boolean; sessionStatus?: SessionStatus; transactions?: Omit<TxEvent, 'sessionId'>[] };
    let finishQuery: ((status: string, options?: FinishOptions) => void) | undefined;
    let holdNextResult = false;
    let releaseResult: (() => void) | undefined;
    let sessionAlive = true;
    let releaseProfiles: (() => void) | undefined;
    let releaseSession: ((error?: AppError) => void) | undefined;
    const profilesReady = holdProfiles ? new Promise<void>(resolve => { releaseProfiles = resolve; }) : Promise.resolve();
    let releaseSettings: (() => void) | undefined;
    const settingsReady = holdSettings ? new Promise<void>(resolve => { releaseSettings = resolve; }) : Promise.resolve();
    const secondLocal = { ...example, id: 'b045ca8f-8d23-4e33-8f11-0878c1c223af', label: 'Second Local', environment: 'local' };
    let joinTarget = '/fixtures/orders.sqlite';
    let joinPreview: { id: string; target: string } | undefined;
    const sqlite = { ...example, id: '7d4fa964-b519-4cc2-9c7d-caf8dd2391e1', label: 'Local SQLite', engine: 'sqlite', database: 'main' };
    const azure = { ...example, host: 'qa.postgres.database.azure.com', user: 'reader@example.com', entra: {
      tenantId: 'ddddd9a8-715b-461a-b010-9cfeec4abea9', clientId: '444449a8-715b-461a-b010-9cfeec4abea9',
    } };
    let profiles = JSON.parse(localStorage.getItem('rowquill.fixture.profiles') ?? JSON.stringify(empty ? [] : crossSource ? [example, sqlite] : entraTransaction ? [azure] : extraLocal ? [example, secondLocal] : [example]));
    const host = window as unknown as Record<string, unknown>;
    host.__rowquillTableRequests = tableRequests;
    host.isTauri = true;
    let gitFileText = 'SELECT 30;';
    let pendingJoin: (() => void) | undefined;
    let holdJoin = false;
    let hiddenMetadata = false;
    let holdInspect = false;
    const pendingInspect: (() => void)[] = [];
    let fileRevision = 'revision-1';
    host.__rowquillFixture = { setGitFile: (text: string) => { gitFileText = text; }, engineCalls, exports, workbookExports, textExports, tableExports, diagramExports, tableEdits, invocations, openedReadOnly, queryRequests, releaseRemoval: () => releaseRemoval?.(), finishQuery: (status: string, options?: FinishOptions) => finishQuery?.(status, options),
      replaceTarget: (limited = false) => { targetReplaced = true; physicalIdentity = !limited; leaseExpiry = 0; probeId = null; targetRevision++; },
      expireLease: () => { leaseExpiry = 0; }, exportedAudits,
      setReviewLifetime: (milliseconds: number) => { reviewLifetime = milliseconds; },
      disconnectSession: () => { sessionAlive = false; }, releaseProfiles: () => releaseProfiles?.(), releaseSession: (error?: AppError) => releaseSession?.(error),
      releaseSettings: (settings: unknown) => {
        localStorage.setItem('rowquill.fixture.productivity', JSON.stringify(settings));
        releaseSettings?.();
      }, failSaves: () => { saveUnavailable = true; }, stageGitFile: () => { externallyStaged = true; },
      retargetJoin: () => { joinTarget = '/fixtures/replacement.sqlite'; },
      failActivity: () => { activityUnavailable = true; }, failDebuggerClose: () => { debuggerCloseUnavailable = true; }, close: () => {
      const id = events.get('tauri://close-requested');
      return id === undefined ? undefined : callbacks.get(id)?.({ event: 'tauri://close-requested', id, payload: null });
    } };
    host.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
    Object.assign(host.__rowquillFixture as object, {
      hideDraftsOnRestart: () => { localStorage.setItem('rowquill.fixture.hidden', 'next'); },
      trustTarget: () => { trusted = true; },
      setRefresh: (next: Partial<typeof refresh>) => { Object.assign(refresh, next); },
      finishRefresh: () => { refreshing.forEach(job => job.finish()); },
      refreshLog: () => ({ sources: refreshSources, most: mostRefreshes, active: refreshing.size }),
      replaceSessions: () => { for (const id of sessionConnections.keys()) staleSessions.add(id); },
      changeMasking: () => {
        const event = 'safety-masking-changed';
        const callback = events.get(event);
        if (callback !== undefined) callbacks.get(callback)?.({ event, id: callback, payload: id });
      },
      holdJoin: () => { holdJoin = true; },
      releaseJoin: () => { holdJoin = false; pendingJoin?.(); },
      revokeMetadata: () => { hiddenMetadata = true; generation++; },
      refreshCatalog: () => { generation++; },
      holdInspect: () => { holdInspect = true; },
      releaseInspect: () => { holdInspect = false; pendingInspect.splice(0).forEach(release => release()); },
      changeFile: () => { fileRevision = 'revision-2'; },
      seedHistory: (items: HistoryItem[]) => { history.push(...items); },
      holdNextResult: () => { holdNextResult = true; },
      releaseResult: () => { holdNextResult = false; releaseResult?.(); releaseResult = undefined; },
    });
    host.__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main', windowLabel: 'main' } },
      transformCallback(callback: (payload: unknown) => void) { const id = ++callbackId; callbacks.set(id, callback); return id; },
      unregisterCallback(id: number) { callbacks.delete(id); },
      async invoke(command: string, args: Record<string, unknown> = {}) {
        invocations.push(command);
        switch (command) {
          case 'plugin:event|listen': events.set(String(args.event), Number(args.handler)); return Number(args.handler);
          case 'plugin:event|unlisten': case 'plugin:window|destroy': return;
          case 'app_info': return { name: 'RowQuill', version: '1.0.0', credentialStorage: 'windows' };
          case 'prepare_plpgsql_debugger': return { signature: '"public"."apply_value"(IN n integer)',
            callSql: 'CALL "public"."apply_value"($1::pg_catalog.text::"pg_catalog"."int4")', arguments: [{ name: 'n', dataType: 'integer' }],
            source: '\nDECLARE total integer;\nBEGIN\n  total := n + 1;\n  PERFORM total;\n  RAISE NOTICE \'ok\';\nEND;\n' };
          case 'start_plpgsql_debugger': {
            const deliver = (args.updates as { onmessage: (message: unknown) => void }).onmessage;
            debugRuns.set(String(args.runId), deliver);
            deliver({ type: 'paused', line: 5, variables: debugVariables, variablesLimited: false, breakpoints: [5] });
            return;
          }
          case 'act_plpgsql_debugger': {
            const deliver = debugRuns.get(String(args.runId));
            if ((args.action as { kind: string }).kind === 'toggleBreakpoint') {
              await new Promise(resolve => setTimeout(resolve, 150));
              deliver?.({ type: 'paused', line: 5, variables: debugVariables, variablesLimited: false, breakpoints: [] });
              return;
            }
            if (debuggerFailure) {
              debugRuns.delete(String(args.runId));
              deliver?.({ type: 'failed', error: { code: 'debug_failed', message: 'order 8 is locked', details: 'SQLSTATE 55000', retryable: false } });
              return;
            }
            deliver?.({ type: 'paused', line: 6, variables: debugVariables, variablesLimited: false, breakpoints: [5] });
            return;
          }
          case 'stop_plpgsql_debugger': debugRuns.get(String(args.runId))?.({ type: 'stopped' }); return;
          case 'close_plpgsql_debugger':
            debugRuns.clear();
            if (debuggerCloseUnavailable) throw new Error('Debugger transaction closure could not be confirmed.');
            return;
          case 'begin_entra_sign_in': return { userCode: 'ABCD-1234', expiresIn: 900 };
          case 'finish_entra_sign_in': return new Promise((finish, reject) => {
            entraFlows.set(String(args.flowId), { finish, cancel: () => reject(new Error('Sign-in cancelled.')) });
          });
          case 'open_entra_verification': {
            const flow = entraFlows.get(String(args.flowId));
            flow?.finish({ connection: { database: 'postgres', serverVersion: '16.16' }, canRemember: false });
            entraFlows.delete(String(args.flowId));
            return;
          }
          case 'cancel_entra_sign_in': {
            entraFlows.get(String(args.flowId))?.cancel();
            entraFlows.delete(String(args.flowId));
            return;
          }
          case 'forget_entra_sign_in': return;
          case 'remove_connection': {
            if (holdRemoval) await new Promise<void>(release => { releaseRemoval = release; });
            profiles = profiles.filter((profile: typeof example) => profile.id !== args.connectionId);
            localStorage.setItem('rowquill.fixture.profiles', JSON.stringify(profiles));
            return;
          }
          case 'preview_cross_source':
            joinPreview = { id: String(args.jobId), target: joinTarget };
            return {
              previewId: joinPreview.id, leftTarget: 'postgres@localhost:5432/postgres', rightTarget: joinTarget,
              left: { rows: 3, rowLimited: false, columns: ['customer'] }, right: { rows: 2, rowLimited: false, columns: ['customer'] },
              inputRowLimit: 2000, outputRowLimit: 5000, byteLimit: 4194304, cellByteLimit: 65536,
            };
          case 'run_cross_source':
            if (joinPreview?.id !== args.previewId || joinPreview?.target !== joinTarget) {
              throw { code: 'join_preview_stale', message: 'The source selection or connection changed. Preview the sources again.' };
            }
            return {
              data: { columns: ['Left · customer', 'Right · customer'], rows: [['Sài Gòn', 'Sài Gòn']] },
              left: { rows: 3, rowLimited: false, byteLimited: false }, right: { rows: 2, rowLimited: false, byteLimited: false },
              outputLimited: false,
            };
          case 'cancel_cross_source':
            if (joinPreview?.id === args.jobId) joinPreview = undefined;
            return;
          case 'choose_git_workspace': return git;
          case 'git_workspace_status': return externallyStaged ? { ...git, files: [{ ...git.files[0], working: null }, git.files[1]] } : git;
          case 'git_workspace_diff': return { text: args.layer === 'staged' ? "-SELECT 10;\n+SELECT 20;\n" : "-SELECT 20;\n+SELECT 30;\n", truncated: false };
          case 'open_git_sql': return { name: 'orders.sql', text: gitFileText, path: 'C:\\fixtures\\sql\\reports\\orders.sql' };
          case 'inspect_server_activity': {
            if (activityUnavailable) throw new Error('The activity connection closed.');
            return { lockCoverage: 'postgres', truncated: false, sessions: [
            { id: '62', user: 'postgres', state: 'active', stateSeconds: 4, transactionSeconds: 5, waitType: 'Lock', waitEvent: 'transactionid', blockers: ['42'] },
            { id: '42', user: 'postgres', state: 'idle in transaction', stateSeconds: 25, transactionSeconds: 31, waitType: 'Client', waitEvent: 'ClientRead', blockers: [] },
            ] };
          }
          case 'list_profiles': await profilesReady; return profiles;
          case 'view_rules': {
            const scope = args.scope as ViewRuleScope;
            const key = 'rowquill.fixture.view-rules:' + JSON.stringify([scope.profileId, scope.source, scope.columns]);
            if (args.change) localStorage.setItem(key, JSON.stringify(args.change));
            return JSON.parse(localStorage.getItem(key) ?? '{"version":1,"enabled":true,"rules":[]}') as ViewRules;
          }
          case 'prepare_refresh': case 'run_refresh': {
            const source = args.source as { kind: string; profileId?: string; sql?: string; widgetId?: string };
            const widget = (JSON.parse(localStorage.getItem('rowquill.fixture.dashboards') ?? '[]') as { widgets: { id: string; profileId: string; name: string }[] }[])
              .flatMap(item => item.widgets).find(item => item.id === source.widgetId);
            const profileId = source.profileId ?? widget?.profileId;
            if (!trusted) throw { code: 'refresh_target_unverified', message: 'Verify the connection target in Connection safety before refreshing.', retryable: false };
            if (source.sql && !/^\s*SELECT\b/i.test(source.sql)) throw { code: 'refresh_select', message: 'Refresh requires one read-only SELECT with no parameters or unverified functions.', retryable: false };
            if (command === 'prepare_refresh') return { profileId, revision: targetRevision };
            refreshSources.push(widget?.name ?? source.sql);
            const runId = String(args.runId);
            await new Promise<void>((resolve, reject) => {
              const end = (settle: () => void) => () => { refreshing.delete(runId); settle(); };
              refreshing.set(runId, { finish: end(resolve), cancel: end(() => reject({ code: 'refresh_cancelled', message: 'Refresh cancelled.', retryable: true })) });
              mostRefreshes = Math.max(mostRefreshes, refreshing.size);
              if (!refresh.hold) refreshing.get(runId)!.finish();
            });
            if (refresh.failing.includes(widget?.name ?? 'console')) throw { code: 'refresh_failed', message: 'Refresh could not read the result.', retryable: true };
            return { columns: ['n', 'customer'], rows: refresh.rows, binary: [], masked: [], truncated: false, elapsedMs: 5 };
          }
          case 'cancel_refresh': refreshing.get(String(args.runId))?.cancel(); return;
          case 'dashboards': {
            type Stored = { id: string; name: string; revision: number; widgets: Record<string, unknown>[] };
            let items = JSON.parse(localStorage.getItem('rowquill.fixture.dashboards') ?? '[]') as Stored[];
            const change = args.change as Record<string, unknown> & { kind: string } | undefined;
            const item = items.find(item => item.id === change?.id);
            const at = item?.widgets.findIndex(widget => widget.id === change?.widgetId) ?? -1;
            if (change?.kind === 'create') items.push({ id: crypto.randomUUID(), name: String(change.name), revision: 1, widgets: [] });
            else if (change && item) {
              item.revision++;
              if (change.kind === 'delete') items = items.filter(other => other !== item);
              if (change.kind === 'rename') item.name = String(change.name);
              if (change.kind === 'removeWidget') item.widgets.splice(at, 1);
              if (change.kind === 'editWidget') Object.assign(item.widgets[at], { name: change.name, gridRect: change.gridRect });
              if (change.kind === 'relinkWidget') item.widgets[at].profileId = change.profileId;
              if (change.kind === 'moveWidget') item.widgets.splice(Number(change.position), 0, ...item.widgets.splice(at, 1));
              if (change.kind === 'addWidget') item.widgets.push({ id: crypto.randomUUID(), name: change.name, profileId: change.profileId, engine: 'postgres', view: change.view, gridRect: { width: 1, height: 2 } });
            }
            localStorage.setItem('rowquill.fixture.dashboards', JSON.stringify(items));
            return items.map(item => ({ ...item, widgets: item.widgets.map(widget => ({ ...widget,
              needsRelink: !profiles.some((profile: typeof example) => profile.id === widget.profileId) })) }));
          }
          case 'safety_settings': return policy(String(args.connectionId));
          case 'save_safety_settings': safetyPolicies.set(String(args.connectionId), args.settings as SafetySettings); return;
          case 'safety_status': return safetyView();
          case 'release_hidden_data': {
            const drafts = JSON.parse(localStorage.getItem('rowquill.fixture.hidden') ?? '[]') as unknown[];
            localStorage.removeItem('rowquill.fixture.hidden');
            return { drafts: args.keep ? drafts : [], bookmarks: [] };
          }
          case 'safety_target': {
            const action = args.action as TargetAction;
            if (action.kind === 'test') probeId = crypto.randomUUID();
            else if (action.kind === 'trust' && action.probeId === probeId) {
              trusted = true; targetReplaced = false; probeId = null; leaseExpiry = 0; targetRevision++;
            } else if (action.kind === 'unlock' && trusted && !targetReplaced
              && profiles.find((item: typeof example) => item.id === args.connectionId)?.label === action.targetName) {
              leaseExpiry = performance.now() + action.minutes * 60_000;
            } else if (action.kind === 'lock') leaseExpiry = 0;
            return safetyView();
          }
          case 'list_audit': {
            const items = auditItems(args.filter as AuditFilter);
            return { items: items.slice(0, 100), nextBefore: items.length > 100 ? items[99].id : null };
          }
          case 'clear_audit': {
            auditEvents = args.connectionId ? auditEvents.filter(item => item.profileId !== args.connectionId) : [];
            return;
          }
          case 'export_audit': exportedAudits.push(auditItems(args.filter as AuditFilter)); return true;
          case 'save_profile': {
            const { profile } = args.request as { profile: typeof example };
            profiles = [...profiles.filter((item: typeof example) => item.id !== profile.id), profile];
            localStorage.setItem('rowquill.fixture.profiles', JSON.stringify(profiles));
            return profile;
          }
          case 'test_connection': {
            const profile = args.profile as typeof example & { engine?: string };
            return { database: profile.database, serverVersion: profile.engine === 'mysql' ? '8.4.13' : profile.engine === 'sqlite' ? '3.50.2' : '16.16' };
          }
          case 'choose_sqlite_file': return 'C:\\fixtures\\orders.sqlite';
          case 'restore_workspace':
            if (failRestore) throw { code: 'workspace', message: 'The workspace could not be read.', retryable: false };
            {
              const snapshot = JSON.parse(localStorage.getItem('rowquill.fixture.workspace') ?? 'null') as { tabs: unknown[] } | null;
              if (snapshot && localStorage.getItem('rowquill.fixture.hidden') === 'next') {
                localStorage.setItem('rowquill.fixture.hidden', JSON.stringify(snapshot.tabs));
                snapshot.tabs = [];
              }
              return snapshot && { ...snapshot, hiddenDrafts: !!localStorage.getItem('rowquill.fixture.hidden') };
            }
          case 'productivity_settings':
            await settingsReady;
            return JSON.parse(localStorage.getItem('rowquill.fixture.productivity') ?? '{"snippets":[],"bookmarks":[],"keymap":{}}');
          case 'save_productivity_settings': localStorage.setItem('rowquill.fixture.productivity', JSON.stringify(args.settings)); return null;
          case 'parameter_presets': {
            const expected = args.expected as typeof example;
            const scope = JSON.stringify([expected.id, expected.database, expected.host, String(args.sql).replace(/\r\n/g, '\n')]);
            const storage = JSON.parse(localStorage.getItem('rowquill.fixture.presets') ?? '{}') as Record<string, { id: string; name: string; values: unknown }[]>;
            const rows = storage[scope] ?? [];
            const change = args.change as { kind: string; id?: string; name?: string; values?: unknown } | undefined;
            if (change?.kind === 'save' || change?.kind === 'duplicate') {
              if (rows.some(item => item.name.toLowerCase() === change.name!.trim().toLowerCase())) throw { message: 'A preset with that name already exists for this query.' };
              rows.push({ id: crypto.randomUUID(), name: change.name!.trim(),
                values: change.kind === 'save' ? change.values : rows.find(item => item.id === change.id)?.values });
            } else if (change?.kind === 'rename') {
              const item = rows.find(item => item.id === change.id);
              if (item) item.name = change.name!.trim();
            } else if (change?.kind === 'delete') {
              storage[scope] = rows.filter(item => item.id !== change.id);
            }
            storage[scope] ??= rows;
            if (change) localStorage.setItem('rowquill.fixture.presets', JSON.stringify(storage));
            return storage[scope];
          }
          case 'query_templates': {
            let items = JSON.parse(localStorage.getItem('rowquill.fixture.templates') ?? '[]') as { id: string }[];
            const change = args.change as { kind: string; id?: string; template?: { id: string } } | undefined;
            if (change?.kind === 'save' && change.template) items = [...items.filter(item => item.id !== change.template?.id), change.template];
            if (change?.kind === 'delete') items = items.filter(item => item.id !== change.id);
            if (change) localStorage.setItem('rowquill.fixture.templates', JSON.stringify(items));
            return items;
          }
          case 'grid_preferences': return JSON.parse(localStorage.getItem('rowquill.fixture.grid') ?? '{"favorites":[],"pins":[]}');
          case 'change_favorite': case 'save_grid_pins': {
            const saved = JSON.parse(localStorage.getItem('rowquill.fixture.grid') ?? '{"favorites":[],"pins":[]}') as {
              favorites: (typeof table)[]; pins: { object: typeof table; columns: string[] }[];
            };
            const identity = (object: typeof table) => JSON.stringify([object.connectionId, object.database, object.schema, object.kind, object.name]);
            if (command === 'save_grid_pins') {
              const pin = args.pins as typeof saved.pins[number];
              saved.pins = saved.pins.filter(item => identity(item.object) !== identity(pin.object));
              saved.pins.push(pin);
            } else {
              const object = args.object as typeof table;
              const index = saved.favorites.findIndex(item => identity(item) === identity(object));
              if (args.action === 'toggle') {
                if (index === -1) saved.favorites.push(object);
                else saved.favorites.splice(index, 1);
              } else {
                const neighbor = index + (args.action === 'earlier' ? -1 : 1);
                if (index >= 0 && neighbor >= 0 && neighbor < saved.favorites.length) {
                  [saved.favorites[index], saved.favorites[neighbor]] = [saved.favorites[neighbor], saved.favorites[index]];
                }
              }
            }
            localStorage.setItem('rowquill.fixture.grid', JSON.stringify(saved));
            return saved;
          }
          case 'generate_table_sql': {
            const object = args.object as typeof table;
            const columns = ['n', 'customer', 'customer_id'].map(name => ({ name, dataType: name === 'customer' ? 'text' : 'bigint', writable: true }));
            const fields = (args.columns as string[] | undefined) ?? columns.map(column => column.name);
            const source = '"' + object.schema + '"."' + object.name + '"';
            const select = fields.map(name => '"' + name + '"').join(', ');
            const sql = args.kind === 'delete' ? 'DELETE FROM ' + source + ' WHERE "n" = :rq_key_num_1;'
              : 'SELECT ' + select + ' FROM ' + source + ';';
            return { sql, columns, keys: [{ column: 'n', parameter: 'rq_key_num_1' }], reconstructed: false };
          }
          case 'save_workspace':
            if (saveUnavailable) throw new Error('The workspace could not be saved.');
            localStorage.setItem('rowquill.fixture.workspace', JSON.stringify(args.snapshot)); return;
          case 'list_children': {
            const parent = args.parent as typeof schema;
            if (parent.kind === 'schema') loaded.add(parent.connectionId);
            const profile = profiles.find((item: typeof example) => item.id === parent.connectionId) as (typeof example & { engine?: string }) | undefined;
            const name = profile?.engine === 'mysql' ? parent.database : profile?.engine === 'sqlite' ? 'main' : 'public';
            const children = parent.kind === 'database' ? [{ ...schema, name, schema: name }, ...(dataTools ? [{ ...schema, name: 'staging', schema: 'staging' }] : [])]
              : parent.kind === 'schema' && tableCount ? Array.from({ length: tableCount }, (_, index) => ({ ...table, name: `table_${index + 1}` }))
              : parent.kind === 'schema' ? [table, ...(dataTools ? [customers] : []), ...(debuggerFixture ? [routine] : [])] : [column];
            return { parent, generation: ++generation, objects: children.map(object => ({ ...object, connectionId: parent.connectionId, database: parent.database, schema: object.kind === 'schema' ? object.name : (parent.schema ?? name) })) };
          }
          case 'inspect_sql': {
            const text = String(args.text);
            if (holdInspect) await new Promise<void>(release => { pendingInspect.push(release); });
            if (args.catalogGeneration !== undefined && args.catalogGeneration !== generation) {
              throw { code: 'stale_catalog', message: 'The database catalog changed. Analyze the SQL again.', retryable: true };
            }
            // Comments keep their length so that offsets still match the document.
            const sql = text.replace(/--[^\n]*/g, comment => ' '.repeat(comment.length));
            const issues: SqlDiagnostic[] = [];
            const find = (pattern: RegExp, code: string, severity: SqlDiagnostic['severity'], message: string, fix?: (match: RegExpMatchArray) => { label: string; replacement: string }) => {
              for (const match of sql.matchAll(pattern)) {
                const span = { startUtf16: match.index, endUtf16: match.index + match[0].length };
                const change = fix?.(match);
                issues.push({ ...span, code, severity, message, statement: sql.slice(0, match.index).split(';').length,
                  fixes: change ? [{ label: change.label, edits: [{ ...span, original: match[0], replacement: change.replacement, declaration: false }] }] : [] });
              }
            };
            find(/quantty/g, 'unknown_column', 'warning', 'o has no column named quantty.', () => ({ label: 'Use quantity', replacement: 'quantity' }));
            find(/DELETE FROM \w+(?=;)/g, 'delete_without_where', 'warning', 'DELETE has no WHERE clause.');
            find(/SELEC\b/g, 'parser', 'error', 'Expected: an SQL statement');
            find(/(\d+),(\d+)(?=;)/g, 'limit_offset', 'info', 'Use explicit LIMIT and OFFSET.', match => ({ label: 'Convert LIMIT syntax', replacement: `${match[2]} OFFSET ${match[1]}` }));
            issues.sort((a, b) => a.startUtf16 - b.startUtf16 || a.endUtf16 - b.endUtf16);
            return { semantic: true, partial: hiddenMetadata, issues };
          }
          case 'sql_outline': {
            // One statement per line is enough here. The Rust tests cover statement boundaries.
            const entries: unknown[] = [];
            let startUtf16 = 0;
            String(args.text).split('\n').forEach((line, index) => {
              if (line.trim()) {
                const parent = entries.length;
                const endUtf16 = startUtf16 + line.length;
                entries.push({ parent: null, kind: 'statement', label: line, line: index + 1, startUtf16, endUtf16 });
                const cte = /WITH (\w+) AS/.exec(line);
                if (cte) entries.push({ parent, kind: 'cte', label: cte[1], line: index + 1, startUtf16: startUtf16 + line.indexOf(cte[1]), endUtf16 });
              }
              startUtf16 += line.length + 1;
            });
            return entries;
          }
          case 'open_sql_file': return { name: 'report.sql', text: 'SELECT 1;\r\nSELECT 2;\r\n', path: 'C:\\fixtures\\report.sql', revision: fileRevision };
          case 'sql_file_unchanged': return args.revision === fileRevision;
          case 'catalog_revision': return generation;
          case 'complete_sql': {
            const { connectionId, text, cursorUtf16 } = args.request as { connectionId: string; text: string; cursorUtf16: number };
            if (connectionId !== id || !/FROM orders o JOIN customers c\s*$/i.test(text.slice(0, cursorUtf16))) return [];
            if (holdJoin) await new Promise<void>(resolve => { pendingJoin = resolve; });
            const space = /\s$/.test(text.slice(0, cursorUtf16)) ? '' : ' ';
            return [
              ['billing_fk', 'ON "c"."id" = "o"."billing_id"'],
              ['shipping_fk', 'ON "c"."id" = "o"."shipping_id" AND "c"."region" = "o"."region"'],
            ].map(([label, detail]) => ({ label: `${label} · o → c`, kind: 'join', detail,
              insertText: space + detail, startUtf16: cursorUtf16, endUtf16: cursorUtf16 }));
          }
          case 'describe_sql_symbol': {
            const { connectionId, text, cursorUtf16 } = args.request as { connectionId: string; text: string; cursorUtf16: number };
            const symbol = [...text.matchAll(/([oc])\.id/g)].find(match => match.index + 2 <= cursorUtf16 && cursorUtf16 <= match.index + 4);
            if (!symbol || connectionId !== id) return null;
            const visible = !hiddenMetadata;
            return { startUtf16: symbol.index + 2, endUtf16: symbol.index + 4,
              status: visible ? 'resolved' : 'unavailable',
              title: visible ? `public.${symbol[1] === 'o' ? 'orders' : 'customers'}.id` : '',
              dataType: visible ? symbol[1] === 'o' ? 'bigint' : 'text' : null, nullable: visible ? false : null,
              comment: visible ? '<img src="x" onerror="document.body.dataset.hoverExecuted=1"> ```literal' : null,
              defaultValue: null, entries: [], restricted: !visible,
            };
          }
          case 'cancel_sql_hover': return;
          case 'rename_sql_symbol': {
            const text = String(args.text);
            if (text[Number(args.cursorUtf16) - 1] !== 'o') throw new Error('Select a table alias.');
            return { name: 'o', edits: [...text.matchAll(/\bo\b/g)].map(match => ({
              startUtf16: match.index, endUtf16: match.index + 1, original: 'o', replacement: String(args.newName),
              declaration: match.index === text.lastIndexOf(' o;') + 1,
            })) };
          }
          case 'load_schema': {
            const scope = args.scope as typeof schema;
            const context = { connectionId: scope.connectionId, database: scope.database, schema: scope.name };
            const foreignKey = { name: 'orders_customer_fk', columns: ['customer'], target: { ...customers, ...context }, targetColumns: ['n'], rules: 'ON DELETE RESTRICT' };
            return { scope, engine: 'postgres', relations: [
              { object: { ...table, ...context }, columns: tableColumns, primaryKey: ['n'], definitions: {}, plainTable: true, foreignKeys: [foreignKey] },
              { object: { ...customers, ...context }, columns: tableColumns.slice(0, 1), primaryKey: ['n'], definitions: {}, plainTable: true, foreignKeys: [] },
            ] };
          }
          case 'access_diagram_layout':
          case 'access_query_design': {
            const scope = args.scope as typeof schema;
            const target = JSON.stringify([scope.connectionId, scope.database, scope.name]);
            const storage = command === 'access_diagram_layout' ? diagramLayouts : queryDesigns;
            if (args.change) storage.set(target, args.change);
            return storage.get(target) ?? (command === 'access_diagram_layout' ? {} : null);
          }
          case 'export_diagram': diagramExports.push(args.image); return true;
          case 'build_query_draft': {
            const scope = args.scope as typeof schema;
            const model = args.model as import('../../src/features/schema/queryDesign').SelectModel;
            const values = args.values as Record<number, string>;
            if (model.sources.slice(1).some(source => !source.join?.pairs.length)) throw new Error('Each join must connect its new source to an earlier source with a column pair.');
            const parameters = model.predicates.filter(item => item.operator === 'eq').map((_, index) => `rq_value_${index + 1}`);
            const bindings = Object.fromEntries(model.predicates.filter(item => item.operator === 'eq').flatMap((item, index) => values[item.id] === undefined ? [] : [[parameters[index], { kind: item.valueKind, value: values[item.id] }]]));
            const [source, join] = model.sources;
            const sql = [`SELECT "${source.alias}"."n"`, `FROM "${scope.name}"."${source.object.name}" AS "${source.alias}"`,
              ...(join ? [`INNER JOIN "${scope.name}"."${join.object.name}" AS "${join.alias}" ON "${source.alias}"."customer" = "${join.alias}"."n"`] : []),
              ...(parameters.length ? [`WHERE "${source.alias}"."n" = :${parameters[0]}`] : [])].join('\n') + ';';
            return { sql, parameters, bindings };
          }
          case 'compare_schemas': {
            const { target } = args.request as { target: typeof schema };
            return { changes: [
              { object: 'orders', item: 'Column · customer', kind: 'added', before: null, after: 'text', sql: `ALTER TABLE "${target.name}"."orders" ADD COLUMN "customer" text;` },
              { object: 'old_orders', item: 'Relation', kind: 'removed', before: 'Table', after: null, sql: null },
            ] };
          }
          case 'compare_table_data': return { columns: ['n', 'customer'], primaryKey: ['n'], added: 0, removed: 0, changed: 1, equal: 7,
            changes: [{ kind: 'changed', key: [{ value: '5' }], before: [{ value: '5' }, { value: null }], after: [{ value: '5' }, { value: 'Hà Nội' }] }] };
          case 'preview_table_import': return { token: 'fixture-import', fileName: 'orders.csv', targets: ['n', 'customer'],
            preview: { columns: ['n', 'city'], rows: 1, issues: [], sample: [['5', 'Đà Nẵng']] } };
          case 'discard_table_import': return null;
          case 'apply_table_import': {
            const mapping = args.mappings as { target: string }[];
            if (mapping.length !== 2 || mapping[1].target !== 'customer') throw new Error('Missing import mapping');
            return { inserted: 1 };
          }
          case 'export_table_csv': tableExports.push(args.options); return slowExport ? new Promise((_, reject) => {
            cancelExport = () => reject({ code: 'export_cancelled', message: 'The export was cancelled.' });
          }) : { rows: 12500 };
          case 'cancel_table_export': cancelExport?.(); return;
          case 'search_objects': return (args.connectionIds as string[]).filter(id => loaded.has(id))
            .flatMap(connectionId => [schema, table, column].map(object => ({ ...object, connectionId })))
            .filter(object => `${object.schema} ${object.name}`.includes(String(args.query).toLowerCase()));
          case 'preview_object': return 'SELECT *\nFROM "public"."orders"\nLIMIT 200;';
          case 'browse_table': {
            const request = args.request as TableBrowseRequest;
            const { object, filters, columnRules } = request;
            tableRequests.push(request);
            const match = (value: string | null, rule: ColumnRule) => {
              if (rule.op === 'isNull') return value === null;
              if (value === null) return false;
              if (rule.op === 'isEmpty') return value === '';
              if (rule.op === 'oneOf') return rule.values.includes(value);
              if (rule.op === 'eq') return value === rule.value;
              if (rule.op === 'contains') return value.includes(rule.value);
              if (rule.op === 'startsWith') return value.startsWith(rule.value);
              return false;
            };
            const matches = (cells: string[], columns: string[]) => (columnRules ?? []).every(group =>
              group.rules.some(rule => match(cells[columns.indexOf(group.column)] ?? null, rule)));
            const profile = profiles.find((item: typeof example) => item.id === object.connectionId) as (typeof example & { gridReadOnly?: boolean; sqliteReadOnly?: boolean }) | undefined;
            const readOnlyReason = profile?.gridReadOnly ? 'Grid edits are disabled for this connection.' : profile?.sqliteReadOnly ? 'The SQLite file is open read-only.' : null;
            const editable = !readOnlyReason;
            const { host, port, user } = profile ?? example;
            const endpoint = { host, port, user, ssh: null };
            if (object.name === 'customers') {
              const rows = [['1', 'An'], ['9007199254740993', 'Bình']]
                .filter(cells => filters.every(filter => filter.column === 'n' && filter.value === cells[0]) && matches(cells, ['n', 'customer']));
              return { table: { object, endpoint, oid: 31, primaryKey: ['n'], columns: tableColumns },
                rows: rows.map(cells => ({ cells, identity: null })), nextCursor: null, editable: false, foreignKeys: [] };
            }
            const columns = [...tableColumns, { ...tableColumns[0], name: 'customer_id' }];
            const cells = ['9223372036854775807', customer, '9007199254740993'];
            return { table: { object, endpoint, oid: 30, primaryKey: ['n'], columns },
              foreignKeys: [{ name: 'orders_customer_fk', columns: ['customer_id'], target: { ...object, name: 'customers' }, targetColumns: ['n'], rules: '' }],
              rows: matches(cells, columns.map(column => column.name)) ? [{ cells, identity: editable ? { originalPk: ['9223372036854775807'], rowVersion: '12' } : null }] : [],
              nextCursor: null, editable, readOnlyReason, canInsert: editable, canUpdate: editable, canDelete: editable };
          }
          case 'apply_table_edits': {
            tableEdits.push(args.request);
            const { operations } = args.request as { operations: { values: Record<string, string> }[] };
            customer = operations[0].values.customer ?? customer;
            return { status: 'committed', operationIndex: null, error: null };
          }
          case 'resolve_statement': {
            engineCalls.push('resolve ' + args.engine);
            if (args.engine === 'mysql' && String(args.text).includes('\\') && !args.sessionId) {
              throw { code: 'ambiguous_statement', message: 'The statement boundaries are ambiguous.', retryable: false };
            }
            const { anchorUtf16, focusUtf16 } = args.selection as { anchorUtf16: number; focusUtf16: number };
            return anchorUtf16 === focusUtf16 ? { startUtf16: 0, endUtf16: String(args.text).length }
              : { startUtf16: Math.min(anchorUtf16, focusUtf16), endUtf16: Math.max(anchorUtf16, focusUtf16) };
          }
          case 'query_parameter_names': {
            let position = 0;
            return [...new Set(Array.from(String(args.sql).matchAll(/(?<!:):([a-z_]\w*)|\?/gi), match => match[1] ?? `?${++position}`))];
          }
          case 'prepare_write': {
            const { sessionId, tabId, sql, mode, parameters, selection, previewRequested } = args.request as {
              sessionId: string; tabId: string; sql: string; mode: string; parameters?: unknown; selection?: unknown; previewRequested?: boolean;
            };
            if (staleSessions.has(sessionId)) throw { code: 'target_changed', message: 'The connection target changed.', retryable: false };
            const profile = profiles.find((item: typeof example) => item.id === sessionConnections.get(sessionId));
            const production = profile?.environment === 'production';
            const update = /\bUPDATE\b/i.test(sql);
            const deletion = /\bDELETE\b/i.test(sql);
            const commit = /\bCOMMIT\b/i.test(sql);
            if (safetyFixture && production && (update || deletion || commit) && leaseExpiry <= performance.now()) {
              logWrite(profile.id, 'blocked');
              throw { code: 'production_locked', message: 'Production is locked. Verify the target and unlock it before writing.', retryable: false };
            }
            if (!(update || deletion || commit) || !production && !previewRequested) return null;
            const where = /\bWHERE\b/i.test(sql);
            const count = /\bid\s*<=\s*(\d+)/i.exec(sql)?.[1] ?? '1';
            const timeout = /\bslow\b/i.test(sql);
            const supported = (update || deletion) && mode === 'statement' && !timeout;
            const reasons = !where && (update || deletion) ? [update ? 'updateWithoutWhere' : 'deleteWithoutWhere'] : [];
            const reviewId = crypto.randomUUID();
            writeReviews.set(reviewId, {
              scope: JSON.stringify([sessionId, tabId, sql, mode, parameters, selection]),
              expiry: performance.now() + reviewLifetime,
            });
            return {
              reviewId, expiresInMs: reviewLifetime, confirmationRequired: true, threshold: production ? '100' : null,
              guardWarning: production && (!supported || Number(count) > 100), reasons,
              impact: { count: supported ? { kind: 'exact', value: count } : { kind: 'unknown' },
                operation: update ? 'update' : deletion ? 'delete' : null, columns: supported ? ['id', 'status'] : [],
                changedColumns: update ? ['status'] : [],
                rows: supported ? Array.from({ length: Math.min(50, Number(count)) }, (_, index) =>
                  ({ before: [String(index + 1), 'pending'], proposed: update ? ['sent'] : null })) : [],
                limitations: supported ? [] : [timeout ? 'timeout' : 'unpredictableSql'] },
            };
          }
          case 'open_session': {
            sessionAlive = true;
            openedReadOnly.push(args.readOnly === true);
            if (holdSession) await new Promise<void>((resolve, reject) => { releaseSession = error => error ? reject(error) : resolve(); });
            const session = crypto.randomUUID();
            sessionConnections.set(session, String(args.connectionId));
            sessionEngines.set(session, profiles.find((item: typeof example) => item.id === args.connectionId)?.engine ?? 'postgres');
            return session;
          }
          case 'close_session': case 'cancel_explain': stopExplain?.(); stopExplain = undefined; return;
          case 'release_result': return;
          case 'cancel_query': if (!ignoreCancel) window.setTimeout(() => finishQuery?.('cancelled'), 200); return;
          case 'list_plans': return plans.filter(p => p.connectionId === args.connectionId && p.engine === args.engine);
          case 'load_plan': return plans.find(p => p.id === args.id);
          case 'save_plan': {
            const entry = { ...args.plan as NewPlan, id: nextPlan++, createdAt: Date.now() };
            plans.unshift(entry);
            return entry.id;
          }
          case 'delete_plan': {
            const index = plans.findIndex(p => p.id === args.id);
            if (index >= 0) plans.splice(index, 1);
            return;
          }
          case 'explain_query': {
            const { sessionId, mode } = args.request as { sessionId: string; mode: string };
            const engine = sessionEngines.get(sessionId);
            if (engine === 'postgres') return new Promise((_, reject) => {
              stopExplain = () => { invocations.push('explain cancelled'); reject({ code: 'explain_cancelled', message: 'The execution plan was cancelled. The session was closed.', retryable: true }); };
            });
            return { sessionStatus: 'idle', analyzed: mode === 'analyze', root: {
              nodeType: 'Query', children: [{ nodeType: engine === 'mysql' ? 'Table scan on orders' : 'SCAN orders', children: [] }],
            } };
          }
          case 'session_alive': return sessionAlive;
          case 'transaction_status': return entraTransaction ? 'inTransaction' : sessionStatuses.get(String(args.sessionId)) ?? 'idle';
          case 'ack_rows': pending.get(String(args.runId))?.(); return;
          case 'start_query': {
            const { runId, sessionId, tabId, sql, mode, reviewId, parameters, selection } = args.request as {
              runId: string; sessionId: string; tabId: string; sql: string; mode?: string; reviewId?: string; parameters?: unknown; selection?: unknown;
            };
            const connection = sessionConnections.get(sessionId);
            const mutation = /\b(?:UPDATE|DELETE|COMMIT|INSERT|DROP|TRUNCATE)\b/i.test(sql);
            if (connection && safetyFixture && mutation) {
              if (environment === 'production' && leaseExpiry <= performance.now()) {
                logWrite(connection, 'blocked');
                throw { code: 'production_locked', message: 'Production is locked. Verify the target and unlock it before writing.', retryable: false };
              }
              logWrite(connection, 'succeeded');
            }
            if (reviewId) {
              const review = writeReviews.get(reviewId);
              if (!review || review.expiry <= performance.now() ||
                review.scope !== JSON.stringify([sessionId, tabId, sql, mode, parameters, selection])) {
                throw { code: 'write_review_expired', message: 'Review the write again.', retryable: true };
              }
              writeReviews.delete(reviewId);
            }
            engineCalls.push('run ' + mode);
            queryRequests.push({ sql, ...(reviewId ? { reviewId } : {}), ...(parameters && typeof parameters === 'object' ? { parameters } : {}) });
            const deliver = (args.channel as { onmessage: (message: unknown) => void }).onmessage;
            if (failScript && mode === 'script') {
              pending.set(runId, () => {
                pending.delete(runId);
                deliver({ type: 'resultCompleted', runId, resultIndex: 0, affectedRows: '1' });
                deliver({ type: 'finished', runId, status: 'failed', elapsedMs: 12, displayedRows: 1, truncated: false, affectedRows: '1',
                  error: { code: 'query', message: 'division by zero', retryable: false }, sessionClosed: false, sessionStatus: 'idle' });
              });
              deliver({ type: 'resultStarted', runId, resultIndex: 0, columns: ['first'] });
              deliver({ type: 'rows', runId, resultIndex: 0, batchSeq: 0, rows: [['42']] });
              return;
            }
            if (holdQuery) {
              const profile = profiles.find((item: typeof example) => item.id === sessionConnections.get(sessionId));
              const timeoutSeconds = profile?.queryTimeoutSeconds ?? 120;
              deliver({ type: 'started', runId, timeoutSeconds, deadlineAtMs: Date.now() + timeoutSeconds * 1_000 });
              finishQuery = (status, options) => {
                finishQuery = undefined;
                invocations.push(`query ${status}`);
                const { transactions = [], ...summary } = options ?? {};
                for (const event of transactions) deliver({ type: 'transaction', runId, event: { ...event, sessionId } });
                const sessionStatus = summary.sessionStatus ?? sessionStatuses.get(sessionId) ?? 'idle';
                sessionStatuses.set(sessionId, sessionStatus);
                deliver({ type: 'finished', runId, status, elapsedMs: 12, displayedRows: 0, truncated: false, affectedRows: null, error: null, sessionClosed: false, sessionStatus, ...summary });
              };
              deliver({ type: 'resultStarted', runId, resultIndex: 0, columns: ['n'] });
              return;
            }
            if (analysisRows) {
              const { columns, rows, truncated = false } = analysisRows;
              const finish = () => {
                pending.delete(runId);
                deliver({ type: 'resultCompleted', runId, resultIndex: 0 });
                deliver({ type: 'finished', runId, status: 'succeeded', elapsedMs: 12, displayedRows: rows.length,
                  truncated, error: null, sessionClosed: false, sessionStatus: 'idle' });
              };
              deliver({ type: 'resultStarted', runId, resultIndex: 0, columns });
              if (rows.length) {
                pending.set(runId, finish);
                deliver({ type: 'rows', runId, resultIndex: 0, batchSeq: 0, rows });
              } else finish();
              return;
            }
            if (multipleResults) {
              let resultIndex = 0;
              let batchSeq = 0;
              let offset = 0;
              const emit = () => {
                if (offset === 0) deliver({ type: 'resultStarted', runId, resultIndex, columns: ['n', 'customer'] });
                const count = offset === 0 ? 1 : 29;
                const rows = Array.from({ length: count }, (_, index) => [String(offset + index + 1), `Customer ${resultIndex + 1}`]);
                offset += count;
                const emittedAtMs = Date.now();
                pending.set(runId, () => {
                  if (offset === 30) {
                    deliver({ type: 'resultCompleted', runId, resultIndex });
                    if (++resultIndex === 2) {
                      pending.delete(runId);
                      deliver({ type: 'finished', runId, status: 'succeeded', elapsedMs: 25, displayedRows: 60,
                        truncated: false, error: null, sessionClosed: false, sessionStatus: 'idle' });
                      return;
                    }
                    offset = 0;
                  }
                  if (holdNextResult) {
                    holdNextResult = false;
                    releaseResult = () => window.setTimeout(emit, 30);
                  } else window.setTimeout(emit, 30);
                });
                deliver({ type: 'rows', runId, resultIndex, rows, batchSeq: batchSeq++, emittedAtMs });
              };
              emit();
              return;
            }
            if (maskedResult) {
              deliver({ type: 'resultStarted', runId, resultIndex: 0, columns: ['duplicate', 'duplicate', 'note'] });
              deliver({ type: 'rows', runId, resultIndex: 0, batchSeq: 0, rows: [['44', '•••• 1234', null]], masked: [[0, 1]] });
              deliver({ type: 'finished', runId, status: 'succeeded', elapsedMs: 5, displayedRows: 1, truncated: false, affectedRows: '1', error: null, sessionClosed: false, sessionStatus: 'idle' });
              return;
            }
            const columns = large ? ['n', 'customer', ...Array.from({ length: 10 }, (_, index) => `column_${index + 3}`)] : ['n', 'customer'];
            const count = large ? 10000 : 2;
            let offset = 0;
            let batchSeq = 0;
            history.unshift({ id: ++historyId, connectionId: sessionConnections.get(sessionId) ?? id, connectionLabel: example.label, sql, startedAt: Date.now(), status: 'succeeded',
              durationMs: 420, displayedRows: String(count), affectedRows: null, truncated: !!large, errorCode: null, statements: null });
            deliver({ type: 'resultStarted', runId, resultIndex: 0, columns });
            function next() {
              if (offset >= count) {
                pending.delete(runId);
                deliver({ type: 'finished', runId, status: 'succeeded', elapsedMs: 420, truncated: !!large, displayedRows: count, affectedRows: String(large ? 100000 : count), error: null, sessionClosed: false, sessionStatus: entraTransaction ? 'inTransaction' : 'idle' });
                return;
              }
              const size = Math.min(offset === 0 ? 1 : 256, count - offset);
              const rows = Array.from({ length: size }, (_, index) => {
                const n = offset + index;
                if (sql === 'SELECT * FROM changed_orders') return n === 0 ? ['2', 'New city'] : ['3', 'Another city'];
                return [n === 0 ? '9223372036854775807' : String(n + 1), n === 0 ? 'Sài Gòn' : 'Đà Nẵng', ...columns.slice(2).map(name => `${name}:${n}`)];
              });
              offset += size;
              deliver({ type: 'rows', runId, resultIndex: 0, batchSeq: batchSeq++, rows, emittedAtMs: Date.now() });
            }
            pending.set(runId, next);
            window.setTimeout(next, 20);
            return;
          }
          case 'list_history': case 'clear_history': {
            const filter = args.filter as HistoryFilter;
            const matches = history.filter(item => (!filter.connectionId || item.connectionId === filter.connectionId)
              && (!filter.query || item.sql.toLowerCase().includes(filter.query.trim().toLowerCase())) && (!filter.status || item.status === filter.status)
              && (filter.from == null || item.startedAt >= filter.from) && (filter.until == null || item.startedAt < filter.until));
            if (command === 'list_history') return { items: matches, nextCursor: null };
            matches.forEach(item => history.splice(history.indexOf(item), 1));
            return;
          }
          case 'export_result_csv': exports.push(args.spec); return { rows: (args.spec as { rowIds: number[] }).rowIds.length };
          case 'export_result_xlsx': {
            const spec = args.spec as { sheets: { rowIds: number[] }[] };
            const totalRows = spec.sheets.reduce((sum, sheet) => sum + sheet.rowIds.length, 0);
            workbookExports.push(spec);
            const deliver = (args.channel as { onmessage: (message: unknown) => void }).onmessage;
            deliver({ rowsWritten: 0, totalRows, packing: false });
            if (slowExport && workbookExports.length === 1) {
              return new Promise(resolve => cancelWorkbooks.set(String(args.exportId), () => resolve(null)));
            }
            return { rows: totalRows };
          }
          case 'cancel_result_xlsx': {
            const id = String(args.exportId);
            cancelWorkbooks.get(id)?.();
            cancelWorkbooks.delete(id);
            return;
          }
          case 'export_result_text': textExports.push(args); return true;
          default: throw new Error(`Unexpected fixture command ${command}`);
        }
      },
    };
  }, options);
  await page.goto('/');
}
