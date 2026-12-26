import type { AppError, QueryEvent, Row, RunStatus } from '../../ipc/contracts';

export interface ResultState {
  status: 'idle' | 'running' | 'cancelling' | RunStatus;
  columns: string[];
  rows: Row[];
  messages: string[];
  error?: AppError;
  elapsedMs?: number;
  affectedRows?: string;
  displayedRows?: number;
  truncated?: boolean;
  sessionClosed?: boolean;
  batchSeq?: number;
  firstBatchSentAt?: number;
}

export const emptyResult: ResultState = { status: 'idle', columns: [], rows: [], messages: [] };

export function updateResult(result: ResultState, event: QueryEvent): ResultState {
  switch (event.type) {
    case 'resultStarted': return { ...result, columns: event.columns };
    case 'rows': return { ...result, rows: [...result.rows, ...event.rows], batchSeq: event.batchSeq,
      firstBatchSentAt: result.firstBatchSentAt ?? event.emittedAtMs };
    case 'message': return { ...result, messages: [...result.messages.slice(-499), event.message] };
    case 'finished': return { ...result, status: event.status, error: event.error ?? undefined,
      elapsedMs: event.elapsedMs, truncated: event.truncated, displayedRows: event.displayedRows,
      affectedRows: event.affectedRows ?? undefined, sessionClosed: event.sessionClosed };
  }
}
