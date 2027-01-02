import type { SessionStatus } from '../../ipc/contracts';

export interface IdleState {
  sessionId: string;
  status: SessionStatus;
  busy: boolean;
  lastFinishedAtMs: number;
  idleMinutes: number;
  snoozeUntilMs?: number;
}

export function warningAt(state: IdleState) {
  if (!state.sessionId || state.busy || !['inTransaction', 'failedTransaction'].includes(state.status)) return undefined;
  return Math.max(state.lastFinishedAtMs + state.idleMinutes * 60_000, state.snoozeUntilMs ?? 0);
}

export function shouldWarn(state: IdleState, nowMs: number) {
  const deadline = warningAt(state);
  return deadline !== undefined && nowMs >= deadline;
}
