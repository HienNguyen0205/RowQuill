import { expect, test } from 'vitest';
import { resolveStyle } from './formatRules';

test('a02_resolve_style ignores unavailable cells and uses the filtered range', () => {
  const gradient = { kind: 'gradient', id: 'r', column: 0, target: 'background' } as const;
  const first = { kind: 'condition', id: 'a', column: 0, target: 'text', tone: 'warning', condition: { op: 'eq', value: '5' } } as const;
  expect(resolveStyle(null, [gradient], { min: '0', max: '10' })).toBeNull();
  expect(resolveStyle({ kind: 'masked', display: '5' }, [first, gradient], { min: '0', max: '10' })).toBeNull();
  expect(resolveStyle('5', [first, gradient], { min: '0', max: '10' })?.tone).toBe('warning');
  expect(resolveStyle('5', [gradient], { min: '0', max: '10' })?.tone).toBe('gradient-2');
  expect(resolveStyle('5', [gradient], { min: '0', max: '5' })?.tone).toBe('gradient-4');
  expect(resolveStyle('5', [gradient], { min: '5', max: '5' })?.tone).toBe('gradient-2');
});
