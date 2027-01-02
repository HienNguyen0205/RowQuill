import { Channel, invoke, isTauri } from '@tauri-apps/api/core';
import type { WorkbookProgress, WorkbookSpec } from './contracts';
import { getCurrentWindow } from '@tauri-apps/api/window';
import type { AppInfo, CatalogPage, ConnectionProfile, ConnectionTest, CredentialChange, CsvOptions, ExportReport, ExportSpec, HistoryCursor, HistoryFilter, HistoryPage, ObjectRef, QueryEvent, RunId, SavedSqlFile, SessionId, SqlFile, StatementSpan, TextSelection, WorkspaceSnapshot } from './contracts';
import type { EditBatch, EditReport, ExplainMode, ExplainPlan, QueryMode, QueryParameterValues, SessionStatus, TableBrowseRequest, TablePage, TransactionAction, TransactionReport } from './contracts';
import type { CompletionItem, CompletionRequest, Engine, GitLayer, GitPatch, GitSelection, GitSnapshot, ObjectDetails, ProductivitySettings, ServerActivity, SqlInspection, SqlRename } from './contracts';
import type { DataDiff, ImportMapping, ImportPreview, ImportReport, SchemaDiff, SchemaSnapshot } from './contracts';
import type { JoinPreview, JoinRequest, JoinResult } from './contracts';
import type { EntraPrompt, EntraResult } from './contracts';
import type { DebuggerAction, DebuggerEvent, DebuggerRoutine } from './contracts';
import type { NewPlan, PlanSummary, SavedPlan } from './contracts';
import type { FavoriteAction, GridPins, GridPreferences, SqlTemplate, TemplateKind } from './contracts';
import type { HoverInfo } from './contracts';
import type { WriteReview } from './contracts';

export const desktopAvailable = isTauri();
export const appInfo = () => invoke<AppInfo>('app_info');
export const listProfiles = () => invoke<ConnectionProfile[]>('list_profiles');
export const saveProfile = (profile: ConnectionProfile, credential: CredentialChange, sshCredential?: CredentialChange, entraReceipt?: string, targetConfirmation?: string) =>
  invoke<ConnectionProfile>('save_profile', { request: { profile, credential, sshCredential, entraReceipt, targetConfirmation } });
export const saveSafetySettings = (connectionId: string, settings: import('./contracts').SafetySettings) =>
  invoke<void>('save_safety_settings', { connectionId, settings });
export const releaseHiddenData = (connectionId: string, keep: boolean) =>
  invoke<import('./contracts').ReleasedData>('release_hidden_data', { connectionId, keep });
export const safetyStatus = (connectionId: string) => invoke<import('./contracts').SafetyStatus>('safety_status', { connectionId });
export const safetyTarget = (connectionId: string, action: import('./contracts').TargetAction) =>
  invoke<import('./contracts').SafetyStatus>('safety_target', { connectionId, action });
export const onSafetyEvent = (name: 'safety-data-invalidated' | 'safety-masking-changed' | 'safety-warning', handler: (payload: string) => void) =>
  getCurrentWindow().listen<string>(name, event => handler(event.payload));
export const listAudit = (filter: import('./contracts').AuditFilter) => invoke<import('./contracts').AuditPage>('list_audit', { filter });
export const exportAudit = (filter: import('./contracts').AuditFilter) => invoke<boolean>('export_audit', { filter });
export const clearAudit = (connectionId?: string) => invoke<void>('clear_audit', { connectionId });
export const testConnection = (profile: ConnectionProfile, password?: string, sshPassword?: string) =>
  invoke<ConnectionTest>('test_connection', { profile, password, sshPassword });
export const beginEntraSignIn = (profile: ConnectionProfile, flowId: string, remember: boolean) =>
  invoke<EntraPrompt>('begin_entra_sign_in', { profile, flowId, remember });
export const finishEntraSignIn = (flowId: string) => invoke<EntraResult>('finish_entra_sign_in', { flowId });
export const openEntraVerification = (flowId: string) => invoke<void>('open_entra_verification', { flowId });
export const cancelEntraSignIn = (flowId: string) => invoke<void>('cancel_entra_sign_in', { flowId });
export const forgetEntraSignIn = (connectionId: string) => invoke<void>('forget_entra_sign_in', { connectionId });
export const removeConnection = (connectionId: string) => invoke<void>('remove_connection', { connectionId });
export const openCaFile = () => invoke<string | null>('open_ca_file');
export const chooseSshFile = (privateKey: boolean) => invoke<string | null>('choose_ssh_file', { privateKey });
export const listChildren = (parent: ObjectRef, refresh = false) => invoke<CatalogPage>('list_children', { parent, refresh });
export const searchObjects = (connectionIds: string[], query: string) => invoke<ObjectRef[]>('search_objects', { connectionIds, query });
export const catalogRevision = () => invoke<number>('catalog_revision');
export const completeSql = (request: CompletionRequest, engine: Engine) => invoke<CompletionItem[]>('complete_sql', { request, engine });
export const describeSqlSymbol = (request: CompletionRequest, engine: Engine, requestId: string) =>
  invoke<HoverInfo | null>('describe_sql_symbol', { request, engine, requestId });
export const cancelSqlHover = (requestId: string) => invoke<void>('cancel_sql_hover', { requestId });
export const inspectSql = (text: string, cursorUtf16: number, engine: Engine, connectionId?: string, options?: { document?: boolean; catalogGeneration?: number }) =>
  invoke<SqlInspection>('inspect_sql', { text, cursorUtf16, engine, connectionId, ...options });
export const sqlOutline = (text: string, engine: Engine) => invoke<import('./contracts').SqlOutlineEntry[]>('sql_outline', { text, engine });
export const renameSqlSymbol = (text: string, cursorUtf16: number, newName: string) =>
  invoke<SqlRename>('rename_sql_symbol', { text, cursorUtf16, newName });
export const formatSql = (sql: string) => invoke<string>('format_sql', { sql });
export const getObjectDetails = (object: ObjectRef) => invoke<ObjectDetails>('get_object_details', { object });
export const generateTableSql = (object: ObjectRef, kind: TemplateKind, columns?: string[]) =>
  invoke<SqlTemplate>('generate_table_sql', { object, kind, columns });
export const gridPreferences = () => invoke<GridPreferences>('grid_preferences');
export const viewRules = (scope: import('./contracts').ViewRuleScope, change?: import('./contracts').ViewRules) =>
  invoke<import('./contracts').ViewRules>('view_rules', { scope, change });
export const changeFavorite = (object: ObjectRef, action: FavoriteAction, expected: ConnectionProfile) => invoke<GridPreferences>('change_favorite', { object, action, expected });
export const saveGridPins = (pins: GridPins, expected: ConnectionProfile) => invoke<GridPreferences>('save_grid_pins', { pins, expected });
export const previewObject = (object: ObjectRef) => invoke<string>('preview_object', { object });
export const loadSchema = (scope: ObjectRef) => invoke<SchemaSnapshot>('load_schema', { scope });
export const compareSchemas = (source: ObjectRef, target: ObjectRef) => invoke<SchemaDiff>('compare_schemas', { request: { source, target } });
export const compareTableData = (source: ObjectRef, target: ObjectRef) => invoke<DataDiff>('compare_table_data', { request: { source, target } });
export const previewTableImport = (object: ObjectRef) => invoke<ImportPreview | null>('preview_table_import', { object });
export const discardTableImport = (token: string) => invoke<void>('discard_table_import', { token });
export const applyTableImport = (token: string, mappings: ImportMapping[]) => invoke<ImportReport>('apply_table_import', { token, mappings });
export const exportTableCsv = (object: ObjectRef, options: CsvOptions) => invoke<ExportReport | null>('export_table_csv', { object, options });
export const cancelTableExport = () => invoke<void>('cancel_table_export');
export const browseTable = ({ reference, ...request }: TableBrowseRequest) => invoke<TablePage>('browse_table', { request, reference });
export const applyTableEdits = (request: EditBatch) => invoke<EditReport>('apply_table_edits', { request });
export const resolveStatement = (text: string, selection: TextSelection, engine?: ConnectionProfile['engine'], sessionId?: string) => invoke<StatementSpan>('resolve_statement', { text, selection, engine, sessionId });
export const queryParameterNames = (sql: string, engine: Engine) => invoke<string[]>('query_parameter_names', { sql, engine });
export const parameterPresets = (scope: import('./contracts').PresetScope, change?: import('./contracts').PresetChange) =>
  invoke<import('./contracts').ParameterPreset[]>('parameter_presets', { ...scope, change });
export const queryTemplates = (change?: import('./contracts').TemplateChange) =>
  invoke<import('./contracts').QueryTemplate[]>('query_templates', { change });
export const chooseSqliteFile = () => invoke<string | null>('choose_sqlite_file');
export const openSqlFile = () => invoke<SqlFile | null>('open_sql_file');
export const sqlFileUnchanged = (path: string, revision: string) => invoke<boolean>('sql_file_unchanged', { path, revision });
export const chooseGitWorkspace = () => invoke<GitSelection | null>('choose_git_workspace');
export const gitWorkspaceStatus = (repositoryId: string) => invoke<GitSnapshot>('git_workspace_status', { repositoryId });
export const gitWorkspaceDiff = (repositoryId: string, path: string, layer: GitLayer) => invoke<GitPatch>('git_workspace_diff', { repositoryId, path, layer });
export const openGitSql = (repositoryId: string, path: string) => invoke<SqlFile>('open_git_sql', { repositoryId, path });
export const inspectServerActivity = (connectionId: string) => invoke<ServerActivity>('inspect_server_activity', { connectionId });
export const prepareRefresh = (source: import('../features/operations/refresh').RefreshSource, interval?: number) =>
  invoke<import('../features/operations/refresh').RefreshPermission>('prepare_refresh', { source, interval });
export const runRefresh = (source: import('../features/operations/refresh').RefreshSource, permission: import('../features/operations/refresh').RefreshPermission, runId: string, interval?: number) =>
  invoke<import('../features/operations/refresh').RefreshResult>('run_refresh', { source, permission, runId, interval });
export const cancelRefresh = (runId: string) => invoke<void>('cancel_refresh', { runId });
export const dashboards = (change?: import('../features/operations/dashboard').DashboardChange) =>
  invoke<import('../features/operations/dashboard').DashboardModel[]>('dashboards', { change });
export const previewCrossSource = (jobId: string, request: JoinRequest) => invoke<JoinPreview>('preview_cross_source', { jobId, request });
export const runCrossSource = (jobId: string, request: JoinRequest, previewId: string) =>
  invoke<JoinResult>('run_cross_source', { jobId, request, previewId });
export const cancelCrossSource = (jobId: string) => invoke<void>('cancel_cross_source', { jobId });
export const preparePlpgsqlDebugger = (workspaceId: string, object: ObjectRef) =>
  invoke<DebuggerRoutine>('prepare_plpgsql_debugger', { workspaceId, object });
export const startPlpgsqlDebugger = (workspaceId: string, runId: string, args: (string | null)[], breakpoints: number[], onEvent: (event: DebuggerEvent) => void) =>
  invoke<void>('start_plpgsql_debugger', { workspaceId, runId, request: { arguments: args, breakpoints }, updates: new Channel<DebuggerEvent>(onEvent) });
export const actPlpgsqlDebugger = (workspaceId: string, runId: string, action: DebuggerAction) =>
  invoke<void>('act_plpgsql_debugger', { workspaceId, runId, action });
export const stopPlpgsqlDebugger = (workspaceId: string, runId: string) => invoke<void>('stop_plpgsql_debugger', { workspaceId, runId });
export const closePlpgsqlDebugger = (workspaceId: string) => invoke<void>('close_plpgsql_debugger', { workspaceId });
export const saveSqlFile = (name: string, text: string) => invoke<SavedSqlFile | null>('save_sql_file', { name, text });
export const openSession = (connectionId: string, preview = false, readOnly = false) => invoke<SessionId>('open_session', { connectionId, preview, readOnly });
export const closeSession = (sessionId: SessionId) => invoke<void>('close_session', { sessionId });
export const sessionAlive = (sessionId: SessionId) => invoke<boolean>('session_alive', { sessionId });
export const transactionStatus = (sessionId: SessionId) => invoke<SessionStatus>('transaction_status', { sessionId });
export const safetySettings = (connectionId: string) => invoke<import('./contracts').SafetySettings>('safety_settings', { connectionId });
export const cancelQuery = (runId: RunId) => invoke<void>('cancel_query', { runId });
export const ackRows = (runId: RunId, batchSeq: number) => invoke<void>('ack_rows', { runId, batchSeq });
export const prepareWrite = (sessionId: SessionId, tabId: string, sql: string, mode: QueryMode, selection: StatementSpan, parameters?: QueryParameterValues, previewRequested = false) =>
  invoke<WriteReview | null>('prepare_write', { request: { sessionId, tabId, sql, mode, selection, parameters, previewRequested } });
export const startQuery = (sessionId: SessionId, runId: RunId, tabId: string, sql: string, onEvent: (event: QueryEvent) => void, mode: QueryMode, selection: StatementSpan, reviewId?: string, parameters?: QueryParameterValues) =>
  invoke<void>('start_query', { request: { sessionId, runId, tabId, sql, mode, selection, reviewId, parameters }, channel: new Channel<QueryEvent>(onEvent) });
export const transactionAction = (sessionId: SessionId, action: TransactionAction, confirmUnknown = false) =>
  invoke<TransactionReport>('transaction_action', { sessionId, action, confirmUnknown });
export const explainQuery = (sessionId: SessionId, sql: string, mode: ExplainMode, analyzeConfirmed = false, parameters?: QueryParameterValues) =>
  invoke<ExplainPlan>('explain_query', { request: { sessionId, sql, mode, analyzeConfirmed, parameters } });
export const cancelExplain = (sessionId: SessionId) => invoke<void>('cancel_explain', { sessionId });
export const releaseResult = (tabId: string) => invoke<void>('release_result', { tabId });
export const exportResult = (spec: ExportSpec) => invoke<ExportReport | null>('export_result_csv', { spec });
export const exportWorkbook = (exportId: string, spec: WorkbookSpec, progress: (progress: WorkbookProgress) => void) =>
  invoke<ExportReport | null>('export_result_xlsx', { exportId, spec, channel: new Channel<WorkbookProgress>(progress) });
export const cancelWorkbook = (exportId: string) => invoke<void>('cancel_result_xlsx', { exportId });
export const exportResultText = (format: 'insert' | 'json' | 'markdown', text: string, runId?: string) =>
  invoke<boolean>('export_result_text', { format, text, runId });
export const restoreWorkspace = () => invoke<WorkspaceSnapshot | null>('restore_workspace');
export const productivitySettings = () => invoke<ProductivitySettings>('productivity_settings');
export const saveProductivitySettings = (settings: ProductivitySettings) => invoke<void>('save_productivity_settings', { settings });
export const saveWorkspace = (snapshot: WorkspaceSnapshot) => invoke<void>('save_workspace', { snapshot });
export const savePlan = (plan: NewPlan) => invoke<number>('save_plan', { plan });
export const listPlans = (connectionId: string, engine: Engine) => invoke<PlanSummary[]>('list_plans', { connectionId, engine });
export const loadPlan = (id: number) => invoke<SavedPlan>('load_plan', { id });
export const deletePlan = (id: number) => invoke<void>('delete_plan', { id });
export const onWindowClose = (handler: (event: { preventDefault(): void }) => Promise<void>) => getCurrentWindow().onCloseRequested(handler);
export const listHistory = (filter: HistoryFilter = {}, cursor?: HistoryCursor) => invoke<HistoryPage>('list_history', { filter, cursor });
export const clearHistory = (filter: HistoryFilter = {}) => invoke<void>('clear_history', { filter });
