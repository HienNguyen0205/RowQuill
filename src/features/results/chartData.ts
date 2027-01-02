import { accumulator, aggregateDecimal, collect, isAggregate, isColumnId, isDimension, type Accumulator, type Aggregate, type Dimension } from './analysisData';
import { compareDecimal, decimalFromText, decimalString, type Decimal } from './decimal';
import type { VisibleSlice } from './gridModel';

export const chartKinds = ['line', 'bar', 'pie', 'scatter'] as const;
export const chartSorts = ['source', 'asc', 'desc'] as const;
export const chartPointLimit = 2_000;

export interface ChartSpec {
  kind: typeof chartKinds[number];
  x: number;
  y: number;
  series?: number;
  aggregate: Aggregate | 'none';
  sort: typeof chartSorts[number];
}

export interface ChartPoint {
  x: Dimension;
  y: string;
  series?: Dimension;
  xNumber?: Decimal;
  yNumber: Decimal;
}

export interface ChartData {
  points: ChartPoint[];
  issue?: 'missing_column' | 'numeric_x' | 'numeric_y' | 'negative_slice' | 'zero_sum' | 'point_limit' | 'empty';
}

export function isChartSpec(value: unknown): value is ChartSpec {
  if (!value || typeof value !== 'object') return false;
  const spec = value as Partial<ChartSpec>;
  return chartKinds.some(kind => kind === spec.kind) && chartSorts.some(sort => sort === spec.sort)
    && (spec.aggregate === 'none' || isAggregate(spec.aggregate))
    && isColumnId(spec.x) && isColumnId(spec.y) && (spec.series === undefined || isColumnId(spec.series));
}

export function defaultChartSpec(slice: VisibleSlice): ChartSpec {
  const sample = slice.rowIds.slice(0, 32);
  const numbers = slice.columnIds.filter(id => {
    const values = sample.map(row => slice.cell(row, id)).filter(value => typeof value === 'string');
    return values.length > 0 && values.every(decimalFromText);
  });
  const x = slice.columnIds.find(id => !numbers.includes(id)) ?? slice.columnIds[0] ?? 0;
  const y = numbers.find(id => id !== x) ?? numbers[0] ?? (slice.columnIds.includes(x) ? x : 0);
  return { kind: 'bar', x, y, aggregate: numbers.length ? 'sum' : 'count', sort: 'source' };
}

interface ChartGroup { x: Dimension; series?: Dimension; xNumber?: Decimal; values: Accumulator }

export function chartSeries(slice: VisibleSlice, spec: ChartSpec): ChartData {
  if (!isChartSpec(spec) || !slice.columnIds.includes(spec.x) || !slice.columnIds.includes(spec.y)
    || spec.series !== undefined && !slice.columnIds.includes(spec.series)) return { points: [], issue: 'missing_column' };
  const points: ChartPoint[] = [];
  const groups = new Map<string, ChartGroup>();
  const seriesColumn = spec.series;
  const scatter = spec.kind === 'scatter';
  for (const row of slice.rowIds) {
    const x = slice.cell(row, spec.x);
    const y = slice.cell(row, spec.y);
    const series = seriesColumn === undefined ? undefined : slice.cell(row, seriesColumn);
    if (!isDimension(x) || series !== undefined && !isDimension(series)) continue;
    if (typeof y === 'object' && y?.kind === 'masked') continue;
    const xNumber = typeof x === 'string' ? decimalFromText(x) : undefined;
    if (scatter && x === null) continue;
    if (scatter && !xNumber) return { points: [], issue: 'numeric_x' };
    const yNumber = typeof y === 'string' && (spec.aggregate !== 'count' || scatter) ? decimalFromText(y) : undefined;
    if (y === null && spec.aggregate !== 'count') continue;
    if ((spec.aggregate !== 'count' || scatter) && !yNumber) {
      if (y === null && scatter) continue;
      return { points: [], issue: 'numeric_y' };
    }
    if (spec.aggregate === 'none') {
      if (typeof y !== 'string' || !yNumber) continue;
      points.push({ x, y, series, xNumber, yNumber });
    } else {
      const key = JSON.stringify([x, series]);
      let group = groups.get(key);
      if (!group) {
        group = { x, xNumber, series, values: accumulator() };
        groups.set(key, group);
      }
      collect(group.values, y, spec.aggregate, yNumber);
    }
    if (groups.size + points.length > chartPointLimit) return { points: [], issue: 'point_limit' };
  }
  if (spec.aggregate !== 'none') {
    for (const { values, ...group } of groups.values()) {
      const yNumber = aggregateDecimal(values, spec.aggregate);
      if (yNumber) points.push({ ...group, y: decimalString(yNumber), yNumber });
    }
  }
  if (!points.length) return { points, issue: 'empty' };
  if (spec.kind === 'pie') {
    if (points.some(point => point.yNumber.units < 0n)) return { points: [], issue: 'negative_slice' };
    if (points.every(point => point.yNumber.units === 0n)) return { points: [], issue: 'zero_sum' };
  }
  if (spec.sort !== 'source') {
    const numeric = points.every(({ x, xNumber }) => x === null || xNumber !== undefined);
    const collator = new Intl.Collator(undefined, { numeric: true });
    const direction = spec.sort === 'asc' ? 1 : -1;
    points.sort((a, b) => {
      if (a.x === null || b.x === null) return a.x === b.x ? 0 : a.x === null ? 1 : -1;
      return direction * (numeric ? compareDecimal(a.xNumber!, b.xNumber!) : collator.compare(a.x, b.x));
    });
  }
  return { points };
}
