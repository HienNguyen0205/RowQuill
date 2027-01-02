import { localizeMessage } from '../app/strings';

export type CredentialStorage = 'windows' | 'keychain' | 'session';
export interface AppInfo { name: string; version: string; credentialStorage: CredentialStorage }
export interface AppError { code: string; message: string; details?: string; retryable: boolean; sqlPosition?: number }
export type ConnectionId = string;
export type Environment = 'local' | 'development' | 'staging' | 'production';
export type Engine = 'postgres' | 'mysql' | 'sqlite';
export type TlsOptions = { mode: 'verifyFull'; caPem?: string } | { mode: 'disabled' };
export interface EntraConfig { tenantId: string; clientId: string }
export interface SshConfig { host: string; port: number; user: string; knownHosts: string; auth: { method: 'password' } | { method: 'privateKey'; path: string } }
export interface ConnectionProfile {
  id: ConnectionId;
  label: string;
  engine?: Engine;
  host: string;
  port: number;
  database: string;
  user: string;
  tls: TlsOptions;
  entra?: EntraConfig;
  environment: Environment;
  group?: string | null;
  saveHistory: boolean;
  gridReadOnly?: boolean;
  ssh?: SshConfig | null;
  connectTimeoutSeconds?: number;
  queryTimeoutSeconds?: number;
  sqlitePath?: string;
  sqliteReadOnly?: boolean;
}
export type CredentialChange = { kind: 'keep' | 'forget' } | { kind: 'set'; remember: boolean; password: string };
export interface ConnectionTest { serverVersion: string; database: string }
export interface EntraPrompt { userCode: string; expiresIn: number }
export interface EntraResult { connection: ConnectionTest; canRemember: boolean }
export type ObjectKind = 'database' | 'schema' | 'table' | 'view' | 'column' | 'sequence' | 'function';

export interface DebuggerRoutine {
  signature: string;
  source: string;
  callSql: string;
  arguments: { name: string; dataType: string }[];
}
export interface DebuggerVariable {
  name: string;
  dataType: string;
  declarationLine: number;
  value: string | null;
  truncated: boolean;
}
export type DebuggerPaused = { type: 'paused'; line: number; variables: DebuggerVariable[]; variablesLimited: boolean; breakpoints: number[] };
export type DebuggerEvent = DebuggerPaused | { type: 'running' | 'finished' | 'stopped' } | { type: 'failed'; error: AppError };
export type DebuggerAction = { kind: 'continue' | 'stepOver' } | { kind: 'toggleBreakpoint'; line: number };

export interface JoinInput { object: ObjectRef; key: string }
export interface JoinRequest { left: JoinInput; right: JoinInput }
export interface JoinSourcePreview { columns: string[]; rows: number; rowLimited: boolean }
export interface JoinPreview {
  previewId: string;
  leftTarget: string;
  rightTarget: string;
  left: JoinSourcePreview;
  right: JoinSourcePreview;
  inputRowLimit: number;
  outputRowLimit: number;
  byteLimit: number;
  cellByteLimit: number;
}
export interface JoinSourceRead { rows: number; rowLimited: boolean; byteLimited: boolean }
export interface JoinResult {
  data: { columns: string[]; rows: (string | null)[][] };
  masked?: BinaryCell[];
  left: JoinSourceRead;
  right: JoinSourceRead;
  outputLimited: boolean;
}
export interface ObjectRef {
  connectionId: ConnectionId; database: string; schema?: string | null; kind: ObjectKind;
  name: string; relation?: string | null; dataType?: string | null;
}
export interface CatalogPage { parent: ObjectRef; generation: number; objects: ObjectRef[] }
export interface ColumnShape { name: string; dataType: string; nullable: boolean; defaultValue: string | null; special: string | null; collation: string | null }
export interface ForeignKeyShape { name: string; columns: string[]; target: ObjectRef; targetColumns: string[]; rules: string }
export interface RelationShape { object: ObjectRef; columns: ColumnShape[]; primaryKey: string[]; foreignKeys: ForeignKeyShape[]; definitions: Record<string, string>; plainTable: boolean }
export interface SchemaSnapshot { scope: ObjectRef; engine: Engine; relations: RelationShape[] }
export interface DataCell { value: string | null; storage?: string }
export interface DataChange { kind: 'added' | 'removed' | 'changed'; key: DataCell[]; before: DataCell[] | null; after: DataCell[] | null }
export interface DataDiff { columns: string[]; primaryKey: string[]; added: number; removed: number; changed: number; equal: number; changes: DataChange[] }
export interface ImportMapping { source: string; target: string }
export interface ImportPreview {
  token: string; fileName: string; targets: string[];
  preview: { columns: string[]; rows: number; sample: (string | null)[][]; issues: { line: number; message: string }[] };
}
export interface ImportReport { inserted: number }
export interface SchemaChange { object: string; item: string; kind: 'added' | 'removed' | 'changed'; before: string | null; after: string | null; sql: string | null }
export interface SchemaDiff { changes: SchemaChange[] }
export interface ObjectDetails { object: ObjectRef; ddl: string; reconstructed: boolean; foreignKeys: { name: string; target: ObjectRef }[] }
export type TemplateKind = 'select' | 'insert' | 'update' | 'delete' | 'create';
export interface SqlTemplate {
  sql: string;
  columns: { name: string; dataType: string; writable: boolean }[];
  keys: { column: string; parameter: string }[];
  reconstructed: boolean;
}
export interface GridPins { object: ObjectRef; columns: string[] }
export interface GridPreferences { favorites: ObjectRef[]; pins: GridPins[] }
export type FavoriteAction = 'toggle' | 'earlier' | 'later';
export interface CompletionRequest { text: string; cursorUtf16: number; connectionId: string; catalogGeneration: number }
export interface CompletionItem { label: string; kind: 'table' | 'column' | 'join'; startUtf16: number; endUtf16: number; insertText: string; detail?: string }
export interface HoverInfo extends StatementSpan {
  status: 'resolved' | 'ambiguous' | 'unavailable';
  title: string;
  dataType: string | null;
  nullable: boolean | null;
  defaultValue: string | null;
  comment: string | null;
  entries: { kind: 'primaryKey' | 'foreignKey' | 'index' | 'constraint'; name: string; text: string }[];
  restricted: boolean;
}
export interface SqlEdit extends StatementSpan { original: string; replacement: string; declaration: boolean }
export interface SqlFix { label: string; edits: SqlEdit[] }
export interface SqlDiagnostic extends StatementSpan { code: string; message: string; fixes: SqlFix[]; severity: 'error' | 'warning' | 'info'; statement: number }
export interface SqlInspection { semantic: boolean; partial: boolean; issues: SqlDiagnostic[] }
export interface SqlOutlineEntry extends StatementSpan { parent: number | null; kind: 'statement' | 'cte' | 'routine'; label: string; line: number }
export interface SqlRename { name: string; edits: SqlEdit[] }
export type GitLayer = 'working' | 'staged';
export type GitChange = 'added' | 'untracked' | 'modified' | 'deleted' | 'renamed' | 'typeChanged';
export interface GitFile { path: string; staged: GitChange | null; working: GitChange | null; conflicted: boolean }
export interface GitSnapshot { root: string; branch: string; files: GitFile[]; truncated: boolean }
export interface GitSelection extends GitSnapshot { repositoryId: string }
export interface GitPatch { text: string; truncated: boolean }
export interface ServerSession {
  id: string; user: string | null; state: string | null; stateSeconds: number | null;
  transactionSeconds: number | null; waitType: string | null; waitEvent: string | null; blockers: string[];
}
export interface ServerActivity { sessions: ServerSession[]; lockCoverage: 'postgres' | 'innoDb' | 'activityOnly'; truncated: boolean }
export interface TableColumn { name: string; dataType: string; typeOid: number; inputType: string | null; nullable: boolean; editable: boolean; hasDefault: boolean }
export interface TableRef { object: ObjectRef; endpoint: { path?: string; host: string; port: number; user: string; ssh: { host: string; port: number; user: string } | null }; oid: number; primaryKey: string[]; columns: TableColumn[] }
export interface RowIdentity { originalPk: string[]; rowVersion: string }
export interface TableRow { cells: Row; binary?: number[]; masked?: number[]; identity: RowIdentity | null }
export type ColumnRule =
  | { op: 'isNull' } | { op: 'isEmpty' }
  | { op: 'oneOf'; values: string[] }
  | { op: 'eq' | 'ne' | 'contains' | 'startsWith'; value: string }
  | { op: 'lt' | 'lte' | 'gt' | 'gte'; value: string; type: 'number' | 'text' }
  | { op: 'between'; lower: string; upper: string; type: 'number' | 'text' };
export interface ColumnRuleGroup { column: string; rules: readonly ColumnRule[] }
export type FormatRule =
  | { id: string; column: number; kind: 'condition'; target: 'background' | 'text'; tone: 'accent' | 'positive' | 'warning' | 'danger'; condition: ColumnRule }
  | { id: string; column: number; kind: 'gradient'; target: 'background' | 'text' };
export interface ViewRules { version: 1; enabled: boolean; rules: FormatRule[] }
export interface ViewRuleScope { profileId: string; source: string; columns: string[] }
export interface TableBrowseRequest {
  columnRules?: readonly ColumnRuleGroup[];
  object: ObjectRef; filters: { column: string; value: string | null }[];
  sort: { column: string; descending: boolean }[]; cursor: number | null; pageSize: number;
  reference?: boolean;
}
export interface TablePage {
  foreignKeys?: ForeignKeyShape[];
  table: TableRef; rows: TableRow[]; nextCursor: number | null; editable: boolean; readOnlyReason: string | null;
  maskedColumns?: number[];
  canInsert: boolean; canUpdate: boolean; canDelete: boolean;
}
export type EditValues = Record<string, string | null>;
export type EditOperation = { kind: 'insert'; values: EditValues } | { kind: 'update'; identity: RowIdentity; values: EditValues } | { kind: 'delete'; identity: RowIdentity };
export interface EditBatch { table: TableRef; operations: EditOperation[] }
export interface EditReport { status: 'committed' | 'conflict' | 'failed' | 'unknown'; operationIndex: number | null; error: AppError | null }
export interface TextSelection { anchorUtf16: number; focusUtf16: number }
export interface StatementSpan { startUtf16: number; endUtf16: number }
export interface SqlFile { name: string; text: string; path?: string; revision?: string }
export interface SavedSqlFile { name: string; path: string; revision?: string }
export interface WorkspaceDraft {
  id: string; title: string; text: string; savedText: string; connectionId: string;
  selection: TextSelection; eol: '\n' | '\r\n'; path?: string | null; preview?: boolean; readOnly?: boolean; table?: ObjectRef;
  referenceFilters?: TableBrowseRequest['filters'];
}
export type ProductionQueryRisk = 'updateWithoutWhere' | 'deleteWithoutWhere' | 'drop' | 'truncate' | 'unverified';

export type ImpactCount = { kind: 'exact' | 'lowerBound' | 'estimate'; value: string } | { kind: 'unknown' };
export type ImpactLimitation = 'unpredictableSql' | 'unsafeTable' | 'cannotRead' | 'timeout' | 'triggersOrCascades' | 'sampleColumnsLimited' | 'sampleUnavailable';
export interface Impact {
  count: ImpactCount;
  operation: 'update' | 'delete' | null;
  columns: string[];
  changedColumns: string[];
  rows: { before: (string | null)[]; proposed: (string | null)[] | null }[];
  limitations: ImpactLimitation[];
}
export interface WriteReview {
  reviewId: string;
  expiresInMs: number;
  confirmationRequired: boolean;
  threshold: string | null;
  guardWarning: boolean;
  reasons: ProductionQueryRisk[];
  impact: Impact;
}
export interface WorkspaceLayout { explorerWidth: number; resultsHeight: number; explorerHidden: boolean; theme: 'light' | 'dark'; density: 'compact' | 'normal' | 'comfortable' }
export interface WorkspaceSnapshot { activeId: string; tabs: WorkspaceDraft[]; layout: WorkspaceLayout; hiddenDrafts?: boolean }
export type HistoryStatus = 'pending' | 'succeeded' | 'failed' | 'cancelled' | 'timedOut' | 'disconnected' | 'interrupted';
export interface HistoryFilter { connectionId?: string; query?: string; from?: number; until?: number; status?: HistoryStatus }
export interface HistoryCursor { startedAt: number; id: number }
export interface HistoryItem {
  id: number; connectionId: string; connectionLabel: string; sql: string; startedAt: number;
  status: HistoryStatus | null; durationMs: number | null; displayedRows: string | null;
  affectedRows: string | null; truncated: boolean | null; errorCode: string | null;
  statements: { index: number; status: HistoryStatus }[] | null;
}
export interface HistoryPage { items: HistoryItem[]; nextCursor: HistoryCursor | null }
export interface Snippet { id: string; title: string; sql: string }
export interface Bookmark { tabId: string; label: string; selection: TextSelection }
export interface ProductivitySettings { snippets: Snippet[]; bookmarks: Bookmark[]; keymap: Record<string, string>; locale?: 'en-US' | 'vi-VN' | null; splitTabId?: string | null }
export type RunId = string;
export type SessionId = string;
export type RunStatus = 'succeeded' | 'failed' | 'cancelled' | 'disconnected';
export type QueryMode = 'statement' | 'script';
export type QueryParameterValue = { kind: 'auto' | 'text' | 'number'; value: string } | { kind: 'null' };
export type QueryParameterValues = Record<string, QueryParameterValue>;
export interface PresetScope { expected: ConnectionProfile; sql: string }
export interface ParameterPreset { id: string; name: string; values: QueryParameterValues }
export type PresetChange =
  | { kind: 'save'; name: string; values: QueryParameterValues; sensitive: string[] }
  | { kind: 'duplicate' | 'rename'; id: string; name: string }
  | { kind: 'delete'; id: string };
export interface QueryTemplate { id: string; name: string; group: string; engine: Engine | null; sql: string; shortcut: string | null }
export type TemplateChange = { kind: 'save'; template: QueryTemplate } | { kind: 'delete'; id: string };
export type SessionStatus = 'idle' | 'inTransaction' | 'failedTransaction' | 'unknown' | 'disconnected';
export type TransactionAction = 'begin' | 'commit' | 'rollback';
export type TxKind = 'begin' | 'statement' | 'savepoint' | 'release' | 'rollbackTo' | 'commit' | 'rollback' | 'implicitEnd' | 'disconnect';
export interface TxEvent {
  sessionId: SessionId;
  sequence: number;
  kind: TxKind;
  outcome: 'succeeded' | 'failed' | 'cancelled' | 'unknown';
  status: SessionStatus;
  elapsedMs: number;
}
export interface TransactionReport { status: SessionStatus; error: AppError | null; sessionClosed: boolean; transactionEvents?: TxEvent[] }
export type ExplainMode = 'plan' | 'analyze';
export interface PlanNode {
  nodeType: string; relationName?: string | null; indexName?: string | null; startupCost?: number | null; totalCost?: number | null;
  schemaName?: string | null; alias?: string | null; scanRelation?: string | null;
  planRows?: number | null; actualRows?: number | null; actualTotalTime?: number | null; actualLoops?: number | null; children: PlanNode[];
}
export interface ExplainPlan { root: PlanNode; analyzed: boolean; planningTime?: number | null; executionTime?: number | null; sessionStatus: SessionStatus }
export interface NewPlan { connectionId: string; connectionLabel: string; engine: Engine; sql: string; plan: Omit<ExplainPlan, 'sessionStatus'> }
export interface PlanSummary { id: number; connectionLabel: string; sql: string; createdAt: number }
export interface SavedPlan extends PlanSummary { plan: Omit<ExplainPlan, 'sessionStatus'> }
export type Row = (string | null)[];
export interface MaskRule { schema?: string; table?: string; column: string; treatment: 'full' | 'suffix'; token?: boolean }
export interface MaskPolicy { strict: boolean; rules: MaskRule[] }
export interface SafetySettings { affectedRowsLimit: number | null; idleMinutes: number; auditEnabled: boolean; masking: MaskPolicy | null; allowOriginalBackup?: boolean | null }
export type TrustState = 'unverified' | 'limited' | 'verified' | 'changed';
export interface SafetyStatus {
  trust: TrustState;
  changes: ('engine' | 'endpoint' | 'database' | 'user' | 'ssh' | 'file' | 'identity')[];
  revision: number;
  remainingMs: number;
  probeId: string | null;
  sharedProfiles: string[];
  physicalIdentity: boolean;
  /** Saved SQL is hidden since a masking change. */
  reviewRequired: boolean;
}
export interface ReleasedData { drafts: WorkspaceDraft[]; bookmarks: ProductivitySettings['bookmarks'] }
export type TargetAction = { kind: 'test' | 'lock' } | { kind: 'trust'; probeId: string } | { kind: 'unlock'; targetName: string; minutes: number };
export type AuditOperation = 'sql' | 'script' | 'grid' | 'import' | 'analyze' | 'debugger' | 'commit' | 'unlock' | 'backup' | 'restore' | 'transfer' | 'generate';
export type AuditOutcome = 'unknown' | 'approved' | 'blocked' | 'succeeded' | 'failed' | 'cancelled';
export interface AuditFilter { profileId?: string; operation?: AuditOperation; outcome?: AuditOutcome; from?: number; until?: number; before?: number }
export interface AuditItem {
  id: number; operationId: string; profileId: string; occurredAt: number; engine: Engine; operation: AuditOperation; outcome: AuditOutcome;
  durationMs: number | null; affectedRows: string | null; reviewed: boolean;
}
export interface AuditPage { items: AuditItem[]; nextBefore: number | null }
export interface ExportSpec { runId: RunId; resultIndex: number; rowIds: number[]; columnIds: number[]; neutralizeFormulas: boolean; nullMarker: string; utf8Bom: boolean }
export interface WorkbookSheet { resultIndex: number; name: string; rowIds: readonly number[]; columnIds: readonly number[] }
export interface WorkbookSpec { runId: RunId; sheets: WorkbookSheet[] }
export interface WorkbookProgress { rowsWritten: number; totalRows: number; packing: boolean }
export interface CsvOptions { neutralize: boolean; utf8Bom: boolean }
export interface ExportReport { rows: number }
/** Row and column of a value that the row shows as hex. */
export type BinaryCell = [row: number, column: number];
export type QueryEvent =
  | { type: 'started'; runId: RunId; timeoutSeconds: number; deadlineAtMs: number }
  | { type: 'transaction'; runId: RunId; event: TxEvent }
  | { type: 'resultStarted'; runId: RunId; resultIndex: number; columns: string[] }
  | { type: 'rows'; runId: RunId; resultIndex: number; batchSeq: number; rows: Row[]; binary?: BinaryCell[]; masked?: BinaryCell[]; emittedAtMs?: number }
  | { type: 'message'; runId: RunId; message: string }
  | { type: 'resultCompleted'; runId: RunId; resultIndex: number; affectedRows: string }
  | { type: 'truncated'; runId: RunId }
  | { type: 'finished'; runId: RunId; status: RunStatus; elapsedMs: number; truncated: boolean;
      displayedRows: number; affectedRows: string | null; error: AppError | null; sessionClosed: boolean; sessionStatus?: SessionStatus };

export function errorMessage(error: unknown): string {
  const locale = typeof document === 'undefined' ? 'en-US' : document.documentElement.lang;
  if (typeof error === 'string') return localizeMessage(error, locale);
  if (error && typeof error === 'object' && 'message' in error) return localizeMessage(String(error.message), locale, 'code' in error ? String(error.code) : undefined);
  return localizeMessage('Something went wrong.', locale);
}
