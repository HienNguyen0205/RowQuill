import { Channel, invoke, isTauri } from '@tauri-apps/api/core';
import type { AppInfo, ConnectionProfile, ConnectionTest, CredentialChange, QueryEvent, RunId, SessionId, SqlFile, StatementSpan, TextSelection } from './contracts';

export const desktopAvailable = isTauri();
export const appInfo = () => invoke<AppInfo>('app_info');
export const listProfiles = () => invoke<ConnectionProfile[]>('list_profiles');
export const saveProfile = (profile: ConnectionProfile, credential: CredentialChange) =>
  invoke<ConnectionProfile>('save_profile', { profile, credential });
export const testConnection = (profile: ConnectionProfile, password?: string) =>
  invoke<ConnectionTest>('test_connection', { profile, password });
export const openCaFile = () => invoke<string | null>('open_ca_file');
export const resolveStatement = (text: string, selection: TextSelection) => invoke<StatementSpan>('resolve_statement', { text, selection });
export const openSqlFile = () => invoke<SqlFile | null>('open_sql_file');
export const saveSqlFile = (name: string, text: string) => invoke<string | null>('save_sql_file', { name, text });
export const openSession = (connectionId: string) => invoke<SessionId>('open_session', { connectionId });
export const closeSession = (sessionId: SessionId) => invoke<void>('close_session', { sessionId });
export const cancelQuery = (runId: RunId) => invoke<void>('cancel_query', { runId });
export const ackRows = (runId: RunId, batchSeq: number) => invoke<void>('ack_rows', { runId, batchSeq });
export const startQuery = (sessionId: SessionId, runId: RunId, sql: string, onEvent: (event: QueryEvent) => void) =>
  invoke<void>('start_query', { sessionId, runId, sql, channel: new Channel<QueryEvent>(onEvent) });
