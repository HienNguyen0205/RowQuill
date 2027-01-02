import { invoke } from '@tauri-apps/api/core';
import type { Engine, ObjectRef, PlanNode } from './contracts';

export interface DesignColumn { name: string; dataType: string; nullable: boolean; defaultValue?: string | null }
export type DesignKeyKind = 'primary' | 'unique' | 'foreign' | 'index';
export interface DesignKey {
  kind: DesignKeyKind;
  name: string;
  columns: string[];
  targetTable?: string;
  targetColumns?: string[];
}
export type DesignEdit =
  | { kind: 'addColumn' | 'alterColumn'; column: DesignColumn }
  | { kind: 'renameColumn'; from: string; to: string }
  | { kind: 'dropColumn'; name: string }
  | { kind: 'addKey'; key: DesignKey }
  | { kind: 'dropKey'; keyKind: DesignKeyKind; name: string };
export interface DesignRequest {
  scope: ObjectRef;
  table: string;
  design: { mode: 'create'; columns: DesignColumn[]; keys: DesignKey[] } | { mode: 'alter'; edits: DesignEdit[] };
}
export interface DesignPreview {
  changes: { before?: string; after?: string }[];
  sql?: string | null;
  warnings: string[];
  manual: string[];
  catalogGeneration: string;
}
export const previewTableDesign = (request: DesignRequest) =>
  invoke<DesignPreview>('preview_table_design', { request });
export const openTableDesignDraft = (request: DesignRequest, catalogGeneration: string) =>
  invoke<string>('open_table_design_draft', { request, catalogGeneration });

export interface AdviceRequest { connectionId: string; engine: Engine; sql: string; plan: { root: PlanNode } }
export interface IndexAdvice {
  table: ObjectRef;
  columns: string[];
  predicateColumns: { column: string; kind: string }[];
  scan: string;
  totalCost?: number | null;
  indexes: { name: string; columns: string[]; unique: boolean; simple: boolean }[];
  benefit: string;
  writeCost: string;
  sql: string;
}
export interface AdviceReport { candidates: IndexAdvice[]; limitations: string[] }
export const advisePlanIndexes = (request: AdviceRequest) =>
  invoke<AdviceReport>('advise_plan_indexes', { request });
export const openIndexAdviceDraft = (request: AdviceRequest, candidateSql: string) =>
  invoke<string>('open_index_advice_draft', { request, candidateSql });
