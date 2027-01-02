import { afterEach, describe, expect, it, vi } from 'vitest';
import { createRefreshLoop, nextRefresh, type RefreshState } from './refresh';

afterEach(() => { vi.useRealTimers(); });

describe('A07 auto refresh', () => {
  it('a07_next_refresh schedules from the terminal event and does not overlap', async () => {
    vi.useFakeTimers();
    let state: RefreshState = { phase: 'idle', failures: 0 };
    const loop = createRefreshLoop(value => { state = value; });
    let finish: () => void = () => {};
    const read = vi.fn(() => new Promise<void>(resolve => { finish = resolve; }));
    loop.start(read, 5);
    expect(nextRefresh(state, Date.now())).toBeNull();
    await vi.advanceTimersByTimeAsync(8_000);
    expect(read).toHaveBeenCalledTimes(1);
    finish();
    await vi.advanceTimersByTimeAsync(4_999);
    expect(read).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(read).toHaveBeenCalledTimes(2);
    loop.stop();
    finish();
  });

  it('keeps the last success through three failures and requires a new start', async () => {
    vi.useFakeTimers();
    let state: RefreshState = { phase: 'idle', failures: 0 };
    const loop = createRefreshLoop(value => { state = value; });
    const error = { code: 'connection', message: 'Connection lost.' };
    const read = vi.fn<() => Promise<void>>().mockResolvedValueOnce(undefined).mockRejectedValue(error);
    loop.start(read, 5);
    await vi.advanceTimersByTimeAsync(0);
    const lastSuccess = state.succeededAt;
    await vi.advanceTimersByTimeAsync(30_000);
    expect(read).toHaveBeenCalledTimes(4);
    expect(state).toMatchObject({ phase: 'paused', failures: 3, succeededAt: lastSuccess, error });
    loop.runNow();
    expect(read).toHaveBeenCalledTimes(4);
  });

  it('cancels the in-flight request and discards late success', async () => {
    vi.useFakeTimers();
    let state: RefreshState = { phase: 'idle', failures: 0 };
    const loop = createRefreshLoop(value => { state = value; });
    let finish: () => void = () => {};
    const read = vi.fn((_signal: AbortSignal) => new Promise<void>(resolve => { finish = resolve; }));
    loop.start(read, 5);
    loop.stop();
    expect(read.mock.calls[0][0].aborted).toBe(true);
    finish();
    await vi.advanceTimersByTimeAsync(10_000);
    expect(state.phase).toBe('stopped');
    expect(state.succeededAt).toBeUndefined();
  });
});
