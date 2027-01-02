import { useLayoutEffect, useState } from 'react';
import type { AppError, BinaryCell, Row } from '../../ipc/contracts';
import * as ipc from '../../ipc/client';

export type RefreshSource = { kind: 'console'; tabId: string; profileId: string; sql: string }
  | { kind: 'widget'; widgetId: string };
export interface RefreshPermission { profileId: string; revision: number }
export interface RefreshResult {
  columns: string[];
  rows: Row[];
  binary: BinaryCell[];
  masked: BinaryCell[];
  truncated: boolean;
  elapsedMs: number;
}
export interface RefreshState {
  phase: 'idle' | 'running' | 'waiting' | 'paused' | 'stopped';
  intervalMs?: number;
  running?: boolean;
  finishedAt?: number;
  succeededAt?: number;
  failures: number;
  error?: unknown;
}

const initialState: RefreshState = { phase: 'idle', failures: 0 };

export function nextRefresh(state: RefreshState, nowMs: number): number | null {
  if (state.running || state.phase !== 'waiting' || state.intervalMs === undefined || state.finishedAt === undefined) return null;
  return Math.max(nowMs, state.finishedAt + state.intervalMs);
}

const fatalErrors = new Set([
  'authentication', 'dashboard_invalid', 'dashboard_relink', 'entra_sign_in', 'mask_policy_changed', 'mysql_authentication', 'profile_missing',
  'refresh_cancelled', 'refresh_interval', 'refresh_policy_changed', 'refresh_select', 'refresh_target_unverified',
  'ssh_authentication', 'ssh_credential', 'target_changed',
]);

export function refreshMustStop(error: unknown) {
  return typeof error === 'object' && error !== null && 'code' in error && fatalErrors.has(String(error.code));
}

export const refreshCancelled: AppError = { code: 'refresh_cancelled', message: 'Refresh cancelled.', retryable: true };

type Run = (signal: AbortSignal) => Promise<void>;
type Task = { run: Run; intervalMs?: number };

export function createRefreshLoop(notify: (state: RefreshState) => void) {
  let state = initialState;
  let task: Task | undefined;
  let active: AbortController | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;

  function set(next: RefreshState) {
    state = next;
    notify(state);
  }

  function clearTimer() {
    clearTimeout(timer);
    timer = undefined;
  }

  function stop(phase: 'paused' | 'stopped' = 'stopped', error?: unknown) {
    clearTimer();
    task = undefined;
    active?.abort();
    set({ ...state, phase, running: false, error: error ?? state.error });
  }

  async function run() {
    const pending = task;
    if (!pending || active) return;
    clearTimer();
    const controller = new AbortController();
    active = controller;
    set({ ...state, phase: 'running', running: true });
    try {
      await pending.run(controller.signal);
      if (task !== pending || controller.signal.aborted) return;
      const now = Date.now();
      set({ ...state, finishedAt: now, succeededAt: now, failures: 0, error: undefined });
    } catch (error) {
      if (task !== pending || controller.signal.aborted) return;
      set({ ...state, finishedAt: Date.now(), failures: state.failures + 1, error });
      if (state.failures >= 3 || refreshMustStop(error)) stop('paused');
    } finally {
      active = undefined;
      if (task === pending) {
        set({ ...state, phase: pending.intervalMs === undefined ? 'idle' : 'waiting', running: false });
        const next = nextRefresh(state, Date.now());
        if (next === null) task = undefined;
        else timer = setTimeout(() => { void run(); }, next - Date.now());
      } else if (task) {
        void run();
      }
    }
  }

  function start(work: Run, intervalSeconds?: number) {
    clearTimer();
    active?.abort();
    task = { run: work, intervalMs: intervalSeconds === undefined ? undefined : intervalSeconds * 1_000 };
    set({ ...state, intervalMs: task.intervalMs, failures: 0, error: undefined, phase: 'waiting' });
    void run();
  }

  function reset() {
    stop();
    set(initialState);
  }

  return { start, runNow: () => { void run(); }, stop, reset };
}

export function useRefreshLoop(scope: string, enabled = true) {
  const [state, setState] = useState(initialState);
  const [loop] = useState(() => createRefreshLoop(setState));
  useLayoutEffect(() => {
    loop.reset();
    return () => loop.stop();
  }, [loop, scope]);
  useLayoutEffect(() => {
    if (!enabled) loop.stop();
  }, [enabled, loop]);
  useLayoutEffect(() => {
    const stop = () => loop.stop();
    const hidden = () => { if (document.hidden) stop(); };
    window.addEventListener('pagehide', stop);
    document.addEventListener('visibilitychange', hidden);
    return () => {
      window.removeEventListener('pagehide', stop);
      document.removeEventListener('visibilitychange', hidden);
    };
  }, [loop]);
  return { loop, state };
}

export async function readRefresh(source: RefreshSource, permission: RefreshPermission, signal: AbortSignal, interval?: number) {
  if (signal.aborted || document.hidden) throw refreshCancelled;
  const runId = crypto.randomUUID();
  const cancel = () => { void ipc.cancelRefresh(runId).catch(() => {}); };
  signal.addEventListener('abort', cancel, { once: true });
  try {
    const result = await ipc.runRefresh(source, permission, runId, interval);
    if (signal.aborted || document.hidden) {
      if (source.kind === 'console') await ipc.releaseResult(`refresh:${source.tabId}`).catch(() => {});
      throw refreshCancelled;
    }
    return { runId, result };
  } finally {
    signal.removeEventListener('abort', cancel);
  }
}
