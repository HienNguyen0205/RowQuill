import { expect, it } from 'vitest';
import type { Row } from '../../ipc/contracts';
import { compareResults, sharedColumns, suggestedKey, type ResultSnapshot } from './compareResults';

const shot = (columns: string[], rows: Row[]): ResultSnapshot => ({ columns, rows, truncated: false, pinnedAt: 0 });

it('matches by key regardless of row and column order', () => {
  const before = shot(['id', 'n'], [['1', 'a'], ['2', 'b'], ['3', 'c']]);
  const after = shot(['n', 'id'], [['x', '2'], ['a', '1'], ['d', '4']]);
  expect(compareResults(before, after, [0])).toMatchObject({
    diff: { added: 1, removed: 1, changed: 1, equal: 1, primaryKey: ['id'], changes: expect.arrayContaining([
      { kind: 'changed', key: [{ value: '2' }], before: [{ value: '2' }, { value: 'b' }], after: [{ value: '2' }, { value: 'x' }] },
    ]) },
    onlyBefore: [], onlyAfter: [],
  });
});

it('counts repeated whole rows and distinguishes null from text', () => {
  const result = compareResults(shot(['v'], [['a'], ['a'], [null]]), shot(['v'], [['a'], ['NULL']]), []);
  expect(result).toMatchObject({ diff: { primaryKey: ['v'], added: 1, removed: 2, changed: 0, equal: 1 } });
});

it('pairs repeated names by occurrence and lists unpaired columns separately', () => {
  const before = shot(['gone', 'id', 'id', 'id'], [['-', '1', '7', 'x']]);
  const after = shot(['id', 'new', 'id'], [['1', '+', '8']]);
  expect(sharedColumns(before.columns, after.columns)).toEqual([
    { name: 'id', before: 1, after: 0 },
    { name: 'id', before: 2, after: 2 },
  ]);
  expect(compareResults(before, after, [0])).toMatchObject({
    diff: { columns: ['id', 'id'], changed: 1 }, onlyBefore: ['gone', 'id'], onlyAfter: ['new'],
  });
});

it('uses every chosen key column and ignores unshared values', () => {
  const before = shot(['g', 'id', 'gone'], [['x', '1', 'a'], ['x', '2', 'b']]);
  const after = shot(['id', 'g'], [['2', 'x'], ['1', 'x']]);
  expect(compareResults(before, after, [0, 1])).toMatchObject({ diff: { primaryKey: ['g', 'id'], equal: 2 } });
});

it('rejects a key repeated on either side or results without shared columns', () => {
  const repeated = shot(['a'], [['1'], ['1']]);
  const unique = shot(['a'], [['1']]);
  expect(compareResults(repeated, unique, [0])).toBe('duplicateKey');
  expect(compareResults(unique, repeated, [0])).toBe('duplicateKey');
  expect(compareResults(shot(['a'], []), shot(['b'], []), [])).toBe('noSharedColumns');
});

it('suggests the first shared column that is unique and non-null on both sides', () => {
  const before = shot(['g', 'id'], [['x', '1'], ['x', '2']]);
  const after = shot(['id', 'g'], [['1', 'x']]);
  expect(suggestedKey(before, after)).toEqual([1]);
  expect(suggestedKey(shot(['g'], [[null]]), shot(['g'], [['x']]))).toEqual([]);
  expect(suggestedKey(shot(['g'], [['x']]), before)).toEqual([]);
});

it('counts all differences but retains just 100 examples for two full previews', () => {
  const rows = (prefix: string) => Array.from({ length: 10_000 }, (_, i) => [prefix + i]);
  const result = compareResults(shot(['n'], rows('a')), shot(['n'], rows('b')), []);
  expect(result).toMatchObject({ diff: { added: 10_000, removed: 10_000, equal: 0, changed: 0 } });
  expect(result).toHaveProperty('diff.changes.length', 100);
});

it('excludes masked positions, including duplicate names, from comparison keys and values', () => {
  const before = { ...shot(['x', 'x'], [['•••• 1234', '1']]), masked: [[0, 0]] as [number, number][] };
  const after = shot(['x', 'x'], [['secret42', '1']]);
  expect(suggestedKey(before, after)).toEqual([0]);
  const diff = compareResults(before, after, [0]);
  expect(diff).toMatchObject({ diff: { columns: ['x'], equal: 1, changed: 0 } });
  expect(JSON.stringify(diff)).not.toContain('secret42');
});
