import { describe, expect, it } from 'vitest';
import { analysisFixture } from './analysisFixture';
import { chartSeries, type ChartSpec } from './chartData';

const sales = analysisFixture([
  ['Hà Nội', '9007199254740993.2', '2'], ['Cần Thơ', '120.10', '1'], ['Cần Thơ', '0.2', '3'],
  ['<img src=x onerror=alert(1)>', '5.67', '4'], ['Hà Nội', { kind: 'masked', display: '999' }, '5'],
], ['city', 'revenue', 'orders']);
const config: ChartSpec = { kind: 'bar', x: 0, y: 1, aggregate: 'sum', sort: 'source' };

describe('a03_chart_series', () => {
  it('aggregates the selected rows exactly and preserves labels as data', () => {
    for (const kind of ['bar', 'line', 'pie'] as const) {
      expect(chartSeries(sales, { ...config, kind }).points.map(({ x, y }) => [x, y])).toEqual([
        ['Hà Nội', '9007199254740993.2'], ['Cần Thơ', '120.3'], ['<img src=x onerror=alert(1)>', '5.67'],
      ]);
    }
    expect(chartSeries({ ...sales, rowIds: [2, 1] }, config).points[0]).toMatchObject({ x: 'Cần Thơ', y: '120.3' });
    expect(chartSeries(sales, { ...config, series: 2 }).points.find(point => point.series === '1')?.y).toBe('120.1');
  });

  it('preserves source order and sorts scatter coordinates exactly', () => {
    const spec: ChartSpec = { ...config, kind: 'scatter', x: 2, aggregate: 'none' };
    expect(chartSeries(sales, spec).points.map(({ x }) => x)).toEqual(['2', '1', '3', '4']);
    expect(chartSeries(sales, { ...spec, sort: 'asc' }).points.map(({ x }) => x)).toEqual(['1', '2', '3', '4']);
    expect(chartSeries(sales, { ...spec, sort: 'desc' }).points.map(({ x }) => x)).toEqual(['4', '3', '2', '1']);
    expect(chartSeries(sales, { ...spec, x: 0 }).issue).toBe('numeric_x');
    expect(chartSeries(sales, { ...spec, y: 0 }).issue).toBe('numeric_y');
  });

  it('refuses negative, zero-total, or oversized charts', () => {
    const pie = { ...config, kind: 'pie' as const };
    expect(chartSeries(analysisFixture([['A', '-0.01']], ['city', 'revenue']), pie).issue).toBe('negative_slice');
    expect(chartSeries(analysisFixture([['A', '0.00'], ['B', '0']], ['city', 'revenue']), pie).issue).toBe('zero_sum');
    const large = analysisFixture(Array.from({ length: 2_001 }, (_, index) => [String(index), '1']), ['city', 'revenue']);
    expect(chartSeries(large, config)).toEqual({ points: [], issue: 'point_limit' });
    expect(chartSeries({ ...large, rowIds: large.rowIds.slice(1) }, config).points).toHaveLength(2_000);
  });
});
