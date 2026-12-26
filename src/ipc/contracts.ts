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
export interface TextSelection { anchorUtf16: number; focusUtf16: number }
export interface StatementSpan { startUtf16: number; endUtf16: number }
export interface SqlFile { name: string; text: string }
export type RunId = string;
export type SessionId = string;
export type RunStatus = 'succeeded' | 'failed' | 'cancelled' | 'disconnected';
export type Row = (string | null)[];
export type QueryEvent =
  | { type: 'resultStarted'; runId: RunId; resultIndex: number; columns: string[] }
  | { type: 'rows'; runId: RunId; resultIndex: number; batchSeq: number; rows: Row[] }
  | { type: 'message'; runId: RunId; message: string }
  | { type: 'finished'; runId: RunId; status: RunStatus; elapsedMs: number; truncated: boolean;
      displayedRows: number; affectedRows: string | null; error: AppError | null; sessionClosed: boolean };

export function errorMessage(error: unknown): string {
  if (typeof error === 'string') return error;
  if (error && typeof error === 'object' && 'message' in error) return String(error.message);
  return 'Something went wrong.';
}
