import { expect, it } from 'vitest';
import { inkState } from './InkLine';
import { emptyResult, type ResultState } from '../features/results/results';
import type { ConsoleTab } from './workspaceModel';

it.each([
  [{ result: { status: 'running' }, status: 'disconnected' }, 'running'],
  [{ result: { status: 'cancelling' } }, 'running'],
  [{ result: { status: 'cancelled' }, status: 'disconnected', closedByCancel: true }, 'idle'],
  [{ result: { status: 'cancelled', error: { code: 'timeout', message: 'Timed out', retryable: true } } }, 'failed'],
  [{ result: { status: 'succeeded' }, status: 'disconnected' }, 'failed'],
  [{ result: { status: 'succeeded' }, runningTool: true }, 'idle'],
] as const)('uses query and session state for %j', (input, expected) => {
  const result = { ...emptyResult, ...input.result } satisfies ResultState;
  const tab = { id: 'console', title: 'Console', text: '', savedText: '', connectionId: '', eol: '\n', selection: { anchorUtf16: 0, focusUtf16: 0 },
    ...input, result } satisfies ConsoleTab;
  expect(inkState(tab)).toBe(expected);
});
