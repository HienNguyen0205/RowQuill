import { useMemo, useState } from 'react';
import { useMessage } from '../../app/strings';
import { AnalysisScope, ColumnSelect, columnLabel, dimensionLabel } from './AnalysisControls';
import { aggregates, type Dimension } from './analysisData';
import { chartKinds, chartSeries, chartSorts, defaultChartSpec, type ChartData, type ChartPoint, type ChartSpec } from './chartData';
import { alignDecimal, compareDecimal, decimalString, type Decimal } from './decimal';
import type { VisibleSlice } from './gridModel';

const kinds = { line: 'Line chart', bar: 'Bar chart', pie: 'Pie chart', scatter: 'Scatter chart' } as const;
const sorts = { source: 'Loaded order', asc: 'X ascending', desc: 'X descending' } as const;
const issues: Record<NonNullable<ChartData['issue']>, string> = {
  missing_column: 'Choose visible columns for the chart.',
  numeric_x: 'Scatter requires a numeric X axis. Choose a numeric column or another chart type.',
  numeric_y: 'Choose a numeric Y column or use COUNT with Line, Bar, or Pie.',
  negative_slice: 'Pie requires nonnegative values. Filter the rows or choose another chart type.',
  zero_sum: 'Pie requires a positive total. Filter the rows or choose another chart type.',
  point_limit: 'This chart exceeds 2,000 points. Aggregate or filter the rows.',
  empty: 'No chart data. Choose different columns or change the filters.',
};

interface Props {
  slice: VisibleSlice;
  loadedRows?: number;
  spec?: ChartSpec;
  onSpecChange?: (spec: ChartSpec) => void;
}

export function ChartView({ slice, loadedRows, spec, onSpecChange }: Props) {
  const t = useMessage();
  const [customSpec, setCustomSpec] = useState<ChartSpec>();
  const current = useMemo(() => spec ?? customSpec ?? defaultChartSpec(slice), [slice, spec, customSpec]);
  const data = useMemo(() => chartSeries(slice, current), [slice, current]);
  const edit = onSpecChange ?? (spec ? undefined : setCustomSpec);
  const label = (id: number) => columnLabel(slice, id, t('Column'));
  return <section className="analysis-view chart-view" aria-label={t('Chart')}>
    <AnalysisScope slice={slice} loadedRows={loadedRows} />
    {edit && <div className="analysis-controls">
      <label>{t('Chart type')}<select value={current.kind} onChange={event => edit({ ...current, kind: event.target.value as ChartSpec['kind'] })}>
        {chartKinds.map(kind => <option key={kind} value={kind}>{t(kinds[kind])}</option>)}
      </select></label>
      <ColumnSelect slice={slice} label={t('X axis')} value={current.x} onChange={x => { if (x !== undefined) edit({ ...current, x }); }} />
      <ColumnSelect slice={slice} label={t('Y axis')} value={current.y} onChange={y => { if (y !== undefined) edit({ ...current, y }); }} />
      <ColumnSelect slice={slice} label={t('Series')} optional value={current.series} onChange={series => edit({ ...current, series })} />
      <label>{t('Aggregation')}<select value={current.aggregate} onChange={event => edit({ ...current, aggregate: event.target.value as ChartSpec['aggregate'] })}>
        <option value="none">{t('None')}</option>
        {aggregates.map(aggregate => <option key={aggregate} value={aggregate}>{aggregate.toUpperCase()}</option>)}
      </select></label>
      <label>{t('Chart order')}<select value={current.sort} onChange={event => edit({ ...current, sort: event.target.value as ChartSpec['sort'] })}>
        {chartSorts.map(sort => <option key={sort} value={sort}>{t(sorts[sort])}</option>)}
      </select></label>
    </div>}
    {data.issue ? <p className="analysis-message" role="status">{t(issues[data.issue])}</p> : <>
      <ChartPlot points={data.points} kind={current.kind} label={t(kinds[current.kind])} />
      <details className="analysis-chart-data">
        <summary>{t('Chart data')}</summary>
        <div className="analysis-table" tabIndex={0}>
          <table aria-label={t('Chart data')}>
            <thead><tr><th scope="col">{label(current.x)}</th>
              {current.series !== undefined && <th scope="col">{label(current.series)}</th>}
              <th scope="col">{current.aggregate === 'none' ? label(current.y) : `${current.aggregate.toUpperCase()} (${label(current.y)})`}</th></tr></thead>
            <tbody>{data.points.map((point, index) => <tr key={index}><th scope="row">{dimensionLabel(point.x)}</th>
              {current.series !== undefined && <td>{dimensionLabel(point.series ?? null)}</td>}<td className="analysis-number">{point.y}</td></tr>)}</tbody>
          </table>
        </div>
      </details>
    </>}
  </section>;
}

const zero = { units: 0n, scale: 0 };
const plot = { left: 58, top: 18, right: 632, bottom: 185 };
const palette = 8;

function extent(values: readonly Decimal[]) {
  let min = values[0], max = values[0];
  for (const value of values) {
    if (compareDecimal(value, min) < 0) min = value;
    if (compareDecimal(value, max) > 0) max = value;
  }
  return { min, max };
}

function fraction(value: Decimal, min: Decimal, max: Decimal) {
  const ends = alignDecimal(max, min);
  if (ends.left === ends.right) return 0.5;
  const offset = alignDecimal(value, min);
  const scaled = alignDecimal({ units: offset.left - offset.right, scale: offset.scale }, { units: ends.left - ends.right, scale: ends.scale });
  return Number(scaled.left * 1_000_000_000n / scaled.right) / 1_000_000_000;
}

function add(left: Decimal, right: Decimal): Decimal {
  const { left: a, right: b, scale } = alignDecimal(left, right);
  return { units: a + b, scale };
}

function color(index: number) { return `var(--chart-${index % palette})`; }

function abbreviated(value: string) {
  if (value.length < 20) return value;
  return `${Array.from(value).slice(0, 16).join('')}…`;
}

function tooltip(point: ChartPoint) {
  return [dimensionLabel(point.x), point.series === undefined ? undefined : dimensionLabel(point.series), point.y]
    .filter(value => value !== undefined).join(' · ');
}

function ChartPlot({ points, kind, label }: { points: ChartPoint[]; kind: ChartSpec['kind']; label: string }) {
  const series = new Map<Dimension | undefined, ChartPoint[]>();
  const categories = new Map<Dimension, ChartPoint[]>();
  for (const point of points) {
    const line = series.get(point.series);
    if (line) line.push(point); else series.set(point.series, [point]);
    const bars = categories.get(point.x);
    if (bars) bars.push(point); else categories.set(point.x, [point]);
  }
  const seriesIndex = new Map([...series.keys()].map((key, index) => [key, index]));
  const legend = kind === 'pie' ? points.map(point => point.series === undefined
    ? dimensionLabel(point.x) : `${dimensionLabel(point.x)} · ${dimensionLabel(point.series)}`)
    : [...series.keys()].flatMap(key => key === undefined ? [] : [dimensionLabel(key)]);
  return <figure className="analysis-chart">
    <svg role="img" aria-label={label} viewBox={kind === 'pie' ? '0 0 652 205' : '0 0 652 213'}>
      {kind === 'pie' ? <Pie points={points} /> : <Axes points={points} kind={kind} series={series} seriesIndex={seriesIndex} categories={categories} />}
    </svg>
    {legend.length > 0 && <ul className="analysis-legend">{legend.map((entry, index) => <li key={index}>
      <i aria-hidden="true" style={{ backgroundColor: color(index) }} />{entry}
    </li>)}</ul>}
  </figure>;
}

function Pie({ points }: { points: ChartPoint[] }) {
  const total = points.reduce((sum, point) => add(sum, point.yNumber), zero);
  const centerX = 326, centerY = 102, radius = 94;
  const angle = (amount: number) => 2 * Math.PI * amount - Math.PI / 2;
  const position = (radians: number) => `${centerX + radius * Math.cos(radians)} ${centerY + radius * Math.sin(radians)}`;
  let cumulative = zero;
  return points.map((point, index) => {
    const start = fraction(cumulative, zero, total);
    cumulative = add(cumulative, point.yNumber);
    const end = fraction(cumulative, zero, total);
    if (end === start) return null;
    const title = <title>{tooltip(point)}</title>;
    if (end - start === 1) return <circle key={index} cx={centerX} cy={centerY} r={radius} fill={color(index)}>{title}</circle>;
    return <path key={index} d={`M ${centerX} ${centerY} L ${position(angle(start))} A ${radius} ${radius} 0 ${end - start > .5 ? 1 : 0} 1 ${position(angle(end))} Z`}
      fill={color(index)}>{title}</path>;
  });
}

function Axes({ points, kind, series, seriesIndex, categories }: {
  points: ChartPoint[]; kind: 'bar' | 'line' | 'scatter';
  series: Map<Dimension | undefined, ChartPoint[]>;
  seriesIndex: Map<Dimension | undefined, number>;
  categories: Map<Dimension, ChartPoint[]>;
}) {
  const names = [...categories.keys()];
  const namesIndex = new Map(names.map((name, index) => [name, index]));
  const yValues = points.map(point => point.yNumber);
  if (kind === 'bar') yValues.push(zero);
  const yRange = extent(yValues);
  const xRange = kind === 'scatter' ? extent(points.map(point => point.xNumber!)) : undefined;
  const width = plot.right - plot.left;
  const height = plot.bottom - plot.top;
  const x = (point: ChartPoint) => plot.left + width * (xRange ? fraction(point.xNumber!, xRange.min, xRange.max)
    : (namesIndex.get(point.x)! + .5) / names.length);
  const y = (value: Decimal) => plot.bottom - height * fraction(value, yRange.min, yRange.max);
  const axis = kind === 'bar' ? y(zero) : plot.bottom;
  const xLabels = xRange ? [decimalString(xRange.min), decimalString(xRange.max)]
    : [dimensionLabel(names[0]), dimensionLabel(names.at(-1)!)];
  const yLabels = [decimalString(yRange.min), decimalString(yRange.max)];
  return <>
    <path className="analysis-chart-axis" d={`M${plot.left} ${plot.top} V${plot.bottom} H${plot.right} M${plot.left} ${axis} H${plot.right}`} />
    <text x={plot.left - 6} y={plot.top + 5} textAnchor="end"><title>{yLabels[1]}</title>{abbreviated(yLabels[1])}</text>
    <text x={plot.left - 6} y={plot.bottom} textAnchor="end"><title>{yLabels[0]}</title>{abbreviated(yLabels[0])}</text>
    {xLabels[0] === xLabels[1] ? <text x={(plot.left + plot.right) / 2} y={plot.bottom + 19} textAnchor="middle">{abbreviated(xLabels[0])}</text> : <>
      <text x={plot.left} y={plot.bottom + 19}><title>{xLabels[0]}</title>{abbreviated(xLabels[0])}</text>
      <text x={plot.right} y={plot.bottom + 19} textAnchor="end"><title>{xLabels[1]}</title>{abbreviated(xLabels[1])}</text>
    </>}
    {kind === 'bar' ? [...categories.values()].flatMap((bars, category) => {
      const slot = width / names.length;
      const bar = slot * .75 / bars.length;
      return bars.map((point, index) => {
        const value = y(point.yNumber);
        return <rect key={`${category}:${index}`} x={plot.left + category * slot + slot * .125 + index * bar}
          y={Math.min(axis, value)} width={bar * .94} height={Math.max(1, Math.abs(axis - value))} fill={color(seriesIndex.get(point.series)!)}>
          <title>{tooltip(point)}</title>
        </rect>;
      });
    }) : [...series.values()].map((line, index) => <g key={index} fill={color(index)}>
      {kind === 'line' && <polyline points={line.map(point => `${x(point)},${y(point.yNumber)}`).join(' ')} fill="none" stroke={color(index)} strokeWidth="2" />}
      {line.map((point, pointIndex) => <circle key={pointIndex} cx={x(point)} cy={y(point.yNumber)} r={kind === 'scatter' ? 4 : 3}>
        <title>{tooltip(point)}</title>
      </circle>)}
    </g>)}
  </>;
}
