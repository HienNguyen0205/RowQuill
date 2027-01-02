import { describe, expect, it } from 'vitest';
import { profileColumn } from './profile';

describe('a05_profile_column', () => {
  it('interpolates quartiles and reports outliers without rounding the input values', () => {
    expect(profileColumn(['1', '1', '2', '100', null])).toMatchObject({
      nulls: 1, distinct: 3, duplicates: 1, min: '1', max: '100', outliers: ['100'],
      fences: { lower: '-37.25', upper: '64.75' }, top: [{ value: '1', count: 2 }, { value: '2', count: 1 }, { value: '100', count: 1 }],
    });
    expect(profileColumn(['9007199254740993', '9007199254740992']).min).toBe('9007199254740992');
  });

  it('uses ten right-open bins and includes the maximum in the last bin', () => {
    const distribution = profileColumn(Array.from({ length: 11 }, (_, index) => String(index))).histogram;
    expect(distribution.map(({ count }) => count)).toEqual([1, 1, 1, 1, 1, 1, 1, 1, 1, 2]);
    expect(distribution[0]).toEqual({ start: '0', end: '1', count: 1, inclusiveEnd: false });
    expect(distribution.at(-1)).toEqual({ start: '9', end: '10', count: 2, inclusiveEnd: true });
    expect(profileColumn(['-3.5', '-3.5']).histogram).toEqual([{ start: '-3.5', end: '-3.5', count: 2, inclusiveEnd: true }]);
    expect(profileColumn(['1', '2', '100']).fences).toBeUndefined();
  });

  it('tracks exact string frequencies and ignores unavailable values', () => {
    expect(profileColumn([null, null])).toMatchObject({ nulls: 2, distinct: 0, duplicates: 0, top: [], histogram: [] });
    expect(profileColumn(['😺', '👩🏽‍💻', '😺', '', { kind: 'masked', display: '👩🏽‍💻' }, { kind: 'binary' }])).toMatchObject({
      nulls: 0, distinct: 3, duplicates: 1, excluded: 2, histogram: [], top: [
        { value: '😺', count: 2 }, { value: '👩🏽‍💻', count: 1 }, { value: '', count: 1 },
      ],
    });
  });
});
