import { render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { orderedRows, toTsv } from './gridModel';
import { ResultGrid } from './ResultGrid';

it('aligns numbers with an exponent like other numbers', () => {
  const width = vi.spyOn(Element.prototype, 'clientWidth', 'get').mockReturnValue(800);
  const height = vi.spyOn(Element.prototype, 'clientHeight', 'get').mockReturnValue(600);
  const numbers = ['-12.5', '1e300', '1e-5', '-2.5E+7'];
  const texts = ['1e', 'e5', '1e5x', '1.e5'];
  try {
    render(<ResultGrid rows={[...numbers, ...texts].map(value => [value])} columns={['value']} truncated={false} running={false} density="normal" onDensity={() => {}} />);
    const numeric = [...numbers, ...texts].filter(value => screen.getByRole('gridcell', { name: value }).classList.contains('numeric-cell'));
    expect(numeric).toEqual(numbers);
  } finally { width.mockRestore(); height.mockRestore(); }
});

it('filters and sorts by stable row IDs without rounding large integers', () => {
  const rows = [['9223372036854775806', 'live'], ['9223372036854775807', 'LIVE'], [null, 'hidden']];
  expect(orderedRows(rows, 'live', { column: 0, ascending: false }, [0, 1])).toEqual([1, 0]);
  expect(toTsv(rows, ['value', 'value'], [1, 0], [0], true)).toBe('value\n9223372036854775807\n9223372036854775806');
});
