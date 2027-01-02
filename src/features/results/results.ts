import type { AppError, BinaryCell, QueryEvent, Row, RunStatus } from '../../ipc/contracts';

export interface ResultState {
  status: 'idle' | 'running' | 'cancelling' | RunStatus;
  columns: string[];
  rows: Row[];
  binary?: BinaryCell[];
  masked?: BinaryCell[];
  messages: string[];
  error?: AppError;
  elapsedMs?: number;
  affectedRows?: string;
  displayedRows?: number;
  truncated?: boolean;
  sessionClosed?: boolean;
  batchSeq?: number;
  firstBatchSentAt?: number;
  sets?: Record<number, ResultSet>;
}

interface ResultSet { columns: string[]; rows: Row[]; binary?: BinaryCell[]; masked?: BinaryCell[]; affectedRows?: string; firstBatchSentAt?: number }

export const emptyResult: ResultState = { status: 'idle', columns: [], rows: [], messages: [] };

export function updateResult(result: ResultState, event: QueryEvent): ResultState {
  switch (event.type) {
    case 'started': case 'transaction': return result;
    case 'resultStarted':
    case 'rows':
    case 'resultCompleted': {
      const current = result.sets?.[event.resultIndex] ?? { columns: [], rows: [] };
      const next = event.type === 'resultStarted' ? { ...current, columns: event.columns }
        : event.type === 'rows' ? { ...current, rows: [...current.rows, ...event.rows],
          ...(event.binary && { binary: [...current.binary ?? [], ...event.binary.map(([row, column]): BinaryCell => [current.rows.length + row, column])] }),
          ...(event.masked && { masked: [...current.masked ?? [], ...event.masked.map(([row, column]): BinaryCell => [current.rows.length + row, column])] }),
          firstBatchSentAt: current.firstBatchSentAt ?? event.emittedAtMs }
          : { ...current, affectedRows: event.affectedRows };
      return { ...result, ...(event.resultIndex === 0 ? next : {}), sets: { ...result.sets, [event.resultIndex]: next },
        batchSeq: event.type === 'rows' ? event.batchSeq : result.batchSeq };
    }
    case 'message': return { ...result, messages: [...result.messages.slice(-499), event.message] };
    case 'truncated': return { ...result, truncated: true };
    case 'finished': return { ...result, status: event.status, error: event.error ?? undefined,
      elapsedMs: event.elapsedMs, truncated: event.truncated, displayedRows: event.displayedRows,
      affectedRows: event.affectedRows ?? undefined, sessionClosed: event.sessionClosed };
  }
}
