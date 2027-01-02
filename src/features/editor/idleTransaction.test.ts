import { expect, it } from 'vitest';
import { shouldWarn, type IdleState } from './idleTransaction';

it('s08_should_warn only after the idle interval and while a session holds a transaction', () => {
  const open: IdleState = { sessionId: 'session', status: 'inTransaction', busy: false, lastFinishedAtMs: 0, idleMinutes: 5 };
  expect(shouldWarn(open, 299_000)).toBe(false);
  expect(shouldWarn(open, 300_000)).toBe(true);
  expect(shouldWarn({ ...open, status: 'failedTransaction' }, 300_000)).toBe(true);
  expect(shouldWarn({ ...open, busy: true }, 900_000)).toBe(false);
  expect(shouldWarn({ ...open, status: 'idle' }, 900_000)).toBe(false);
  expect(shouldWarn({ ...open, status: 'disconnected' }, 900_000)).toBe(false);
  expect(shouldWarn({ ...open, lastFinishedAtMs: 500_000 }, 799_999)).toBe(false);
  expect(shouldWarn({ ...open, snoozeUntilMs: 600_000 }, 599_999)).toBe(false);
  expect(shouldWarn({ ...open, snoozeUntilMs: 600_000 }, 600_000)).toBe(true);
});
