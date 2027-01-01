import { expect, test } from 'vitest';
import { summarize } from './statistics';

test('g05_summarize preserves bigint, null and text', () => {
  expect(summarize(['9007199254740993', '1', null]).sum).toBe('9007199254740994');
  expect(summarize(['1', '2', null, 'x'])).toEqual({ cells: 4, count: 3, nulls: 1, numbers: 2, sum: '3', avg: '1.5', min: '1', max: '2' });
  expect(summarize(['-0.000001', '0']).avg).toBe('-0.000001');
  expect(summarize([null, { kind: 'binary' }, { kind: 'masked' }])).toMatchObject({ cells: 3, count: 1, numbers: 0, nulls: 1, sum: null });
});
