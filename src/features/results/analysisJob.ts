import { snapshotSlice, type AnalysisSnapshot } from './analysisData';
import { pivot, type PivotResult, type PivotSpec } from './pivot';
import { profileColumn, type ColumnProfile } from './profile';

export type AnalysisJob = { kind: 'pivot'; spec: PivotSpec } | { kind: 'profile'; column: number };
export type AnalysisResult = PivotResult | ColumnProfile;
export interface AnalysisRequest { id: number; job: AnalysisJob; snapshot: AnalysisSnapshot }
export type AnalysisReply = { id: number; result: AnalysisResult } | { id: number; failed: true };

export function runAnalysis({ job, snapshot }: AnalysisRequest): AnalysisResult {
  return job.kind === 'pivot' ? pivot(snapshotSlice(snapshot), job.spec) : profileColumn(snapshot.values.map(row => row[0]));
}
