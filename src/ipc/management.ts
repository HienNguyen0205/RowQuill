import { Channel, invoke } from '@tauri-apps/api/core';
import type { AppError, Engine, ObjectRef } from './contracts';

export type SearchMatch = { kind: 'null' } | { kind: 'exact' | 'contains'; value: string };
export interface SearchRequest { scope: ObjectRef; tables: { name: string; columns: string[] }[]; filter: SearchMatch }
export interface SearchPreview { id: string; tables: number; columns: number; production: boolean }
export interface SearchResult {
  step: { object: ObjectRef; columns: string[]; primaryKey: string[] };
  count: number; lowerBound: boolean; rows: (string | null)[][];
}
export interface SearchReport { results: SearchResult[]; errors: { object: ObjectRef; error: AppError }[]; pending: ObjectRef[] }
export interface SearchProgress { completed: number; total: number }
export const prepareSearch = (request: SearchRequest) => invoke<SearchPreview>('prepare_database_search', { request });
export const runSearch = (id: string, onProgress: (value: SearchProgress) => void) =>
  invoke<SearchReport>('run_database_search', { id, progress: new Channel(onProgress) });
export const cancelSearch = () => invoke<void>('cancel_database_search');

export interface Principal { name: string; host: string | null }
export type Privilege = 'select' | 'insert' | 'update' | 'delete' | 'references';
export type GrantEdit =
  | { kind: 'table'; principal: Principal; schema: string; table: string; privilege: Privilege; revoke: boolean }
  | { kind: 'membership'; principal: Principal; role: Principal; revoke: boolean }
  | { kind: 'create' | 'drop'; principal: Principal; account: boolean };
export interface RoleView {
  current: Principal; principals: Principal[]; memberships: { member: Principal; role: Principal }[];
  grants: { principal: Principal; schema: string; table: string; privilege: string }[];
  stamp: string; partial: boolean;
}
export const listRoles = (connectionId: string) => invoke<RoleView>('list_database_roles', { connectionId });
export const previewGrant = (connectionId: string, expected: string, edit: GrantEdit, confirmation?: string) =>
  invoke<string>('preview_database_grant', { connectionId, expected, edit, confirmation });

export interface BackupPreview { id: string; archive: string; destination: string; toolVersion: string; serverVersion: string; sha256: string | null }
export interface BackupManifest { version: number; engine: Engine; serverVersion: string; formatVersion: number; size: number; sha256: string; tables: number }
export interface BackupProgress { remaining: number; total: number }
export const prepareBackup = (connectionId: string, restore: boolean) => invoke<BackupPreview | null>('prepare_database_backup', { connectionId, restore });
export const runBackup = (id: string, confirmation: string, onProgress: (value: BackupProgress) => void) =>
  invoke<BackupManifest>('run_database_backup', { id, confirmation, progress: new Channel(onProgress) });
export const cancelBackup = () => invoke<void>('cancel_database_backup');
