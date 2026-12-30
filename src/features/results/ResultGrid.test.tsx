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

it('does not animate rows that arrived while a previously viewed result was hidden', () => {
  const width = vi.spyOn(Element.prototype, 'clientWidth', 'get').mockReturnValue(800);
  const height = vi.spyOn(Element.prototype, 'clientHeight', 'get').mockReturnValue(600);
  const animate = vi.fn(() => ({ cancel() {}, finished: Promise.resolve() }));
  const descriptor = Object.getOwnPropertyDescriptor(Element.prototype, 'animate');
  Object.defineProperty(Element.prototype, 'animate', { configurable: true, value: animate });
  const entrances = new Map<string, number>();
  const grid = (count: number) => <ResultGrid rows={Array.from({ length: count }, (_, index) => [String(index)])}
    columns={['value']} runId="run" entrances={entrances} truncated={false} running
    density="normal" onDensity={() => {}} />;
  try {
    const initial = render(grid(1));
    expect(animate).toHaveBeenCalledTimes(1);
    initial.unmount();
    const resumed = render(grid(5));
    expect(animate).toHaveBeenCalledTimes(1);
    resumed.rerender(grid(13));
    expect(animate).toHaveBeenCalledTimes(8);
  } finally {
    width.mockRestore();
    height.mockRestore();
    if (descriptor) Object.defineProperty(Element.prototype, 'animate', descriptor);
    else Reflect.deleteProperty(Element.prototype, 'animate');
  }
});

it('sorts a numeric column exactly and keeps natural ordering for mixed columns', () => {
  const sorted = (values: (string | null)[]) => {
    const rows = values.map(value => [value]);
    return orderedRows(rows, '', { column: 0, ascending: true }, [0]).map(id => rows[id][0]);
  };
  expect(sorted(['1.5', '-5', null, '10.5', '0.5', '-10', '1.25', '2', '0.45']))
    .toEqual(['-10', '-5', '0.45', '0.5', '1.25', '1.5', '2', '10.5', null]);
  expect(sorted(['9007199254740993', '9007199254740992', '-9007199254740993', '-9007199254740992']))
    .toEqual(['-9007199254740993', '-9007199254740992', '9007199254740992', '9007199254740993']);
  expect(sorted(['0.30000000000000000002', '0.30000000000000000001', '1e3', '2E-1']))
    .toEqual(['2E-1', '0.30000000000000000001', '0.30000000000000000002', '1e3']);
  expect(sorted(['1e1002', '1e1001', '-1e1001', '-1e1002']))
    .toEqual(['-1e1002', '-1e1001', '1e1001', '1e1002']);
  expect(sorted(['item 10', 'item 2', '3'])).toEqual(['3', 'item 2', 'item 10']);
});
