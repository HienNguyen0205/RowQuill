export interface AppInfo { name: string; version: string }
export interface AppError { code: string; message: string; details?: string; retryable: boolean; sqlPosition?: number }
export type ConnectionId = string;
export type Environment = 'local' | 'development' | 'staging' | 'production';
export type TlsOptions = { mode: 'verifyFull'; caPem?: string } | { mode: 'disabled' };
export interface ConnectionProfile {
  id: ConnectionId;
  label: string;
  host: string;
  port: number;
  database: string;
  user: string;
  tls: TlsOptions;
  environment: Environment;
  group?: string | null;
  saveHistory: boolean;
}
export type CredentialChange = { kind: 'keep' | 'forget' } | { kind: 'set'; remember: boolean; password: string };
export interface ConnectionTest { serverVersion: string; database: string }
export type ObjectKind = 'database' | 'schema' | 'table' | 'view' | 'column';
export interface ObjectRef {
  connectionId: ConnectionId; database: string; schema?: string | null; kind: ObjectKind;
  name: string; relation?: string | null; dataType?: string | null;
}
export interface CatalogPage { parent: ObjectRef; generation: number; objects: ObjectRef[] }
export interface TextSelection { anchorUtf16: number; focusUtf16: number }
export interface StatementSpan { startUtf16: number; endUtf16: number }
export interface SqlFile { name: string; text: string; path?: string }
export interface SavedSqlFile { name: string; path: string }
export interface WorkspaceDraft {
  id: string; title: string; text: string; savedText: string; connectionId: string;
  selection: TextSelection; eol: '\n' | '\r\n'; path?: string | null; preview?: boolean;
}
export interface WorkspaceLayout { explorerWidth: number; resultsHeight: number; explorerHidden: boolean; theme: 'light' | 'dark'; density: 'compact' | 'normal' | 'comfortable' }
export interface WorkspaceSnapshot { activeId: string; tabs: WorkspaceDraft[]; layout: WorkspaceLayout }
export interface HistoryItem { id: number; connectionId: string; connectionLabel: string; sql: string; startedAt: number }
export interface HistoryPage { items: HistoryItem[]; nextCursor: number | null }
export type RunId = string;
export type SessionId = string;
export type RunStatus = 'succeeded' | 'failed' | 'cancelled' | 'disconnected';
export type Row = (string | null)[];
export interface ExportSpec { runId: RunId; resultIndex: number; rowIds: number[]; columnIds: number[]; neutralizeFormulas: boolean; nullMarker: string }
export interface ExportReport { rows: number }
export type QueryEvent =
  | { type: 'resultStarted'; runId: RunId; resultIndex: number; columns: string[] }
  | { type: 'rows'; runId: RunId; resultIndex: number; batchSeq: number; rows: Row[]; emittedAtMs?: number }
  | { type: 'message'; runId: RunId; message: string }
  | { type: 'finished'; runId: RunId; status: RunStatus; elapsedMs: number; truncated: boolean;
      displayedRows: number; affectedRows: string | null; error: AppError | null; sessionClosed: boolean };

export function errorMessage(error: unknown): string {
  if (typeof error === 'string') return error;
  if (error && typeof error === 'object' && 'message' in error) return String(error.message);
  return 'Something went wrong.';
}
