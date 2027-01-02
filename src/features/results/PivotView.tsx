import { Fragment, useMemo, useState } from 'react';
import { useMessage } from '../../app/strings';
import { AnalysisProgress, AnalysisScope, columnLabel, dimensionLabel } from './AnalysisControls';
import { aggregates, type Aggregate, type Dimension, type Drilldown } from './analysisData';
import type { VisibleSlice } from './gridModel';
import { defaultPivotSpec, pivotLimits, type PivotData, type PivotResult, type PivotSpec } from './pivot';
import { useAnalysis } from './useAnalysis';

const issues: Record<Extract<PivotResult, { issue: string }>['issue'], string> = {
  missing_column: 'Select visible columns for the pivot.',
  missing_measure: 'Add a value field to the pivot.',
  invalid_spec: 'Choose up to 3 row fields, 2 column fields, and 5 value fields.',
  cell_limit: 'This pivot exceeds 50,000 cells. Remove a field or filter the rows.',
  empty: 'No rows to pivot. Change the fields or clear the filters.',
};

const zones = [
  { key: 'rows', label: 'Row fields', add: 'Add to rows' },
  { key: 'columns', label: 'Column fields', add: 'Add to columns' },
  { key: 'measures', label: 'Value fields', add: 'Add to values' },
] as const;

interface Props {
  slice: VisibleSlice;
  loadedRows?: number;
  spec?: PivotSpec;
  onSpecChange?: (spec: PivotSpec) => void;
  onDrilldown?: Drilldown;
}

export function PivotView({ slice, loadedRows, spec, onSpecChange, onDrilldown }: Props) {
  const t = useMessage();
  const [custom, setCustom] = useState<PivotSpec>();
  const current = useMemo(() => spec ?? custom ?? defaultPivotSpec(slice), [slice, spec, custom]);
  const job = useMemo(() => ({ kind: 'pivot' as const, spec: current }), [current]);
  const analysis = useAnalysis(slice, job);
  const edit = onSpecChange ?? (spec ? undefined : setCustom);
  return <section className="analysis-view pivot-view" aria-label={t('Pivot')}>
    <AnalysisScope slice={slice} loadedRows={loadedRows} />
    {edit && <PivotFields slice={slice} spec={current} edit={edit} />}
    {analysis.status !== 'ready' ? <AnalysisProgress {...analysis} /> : 'issue' in analysis.result
      ? <p className="analysis-message" role="status">{t(issues[analysis.result.issue])}</p>
      : <PivotTable slice={slice} spec={current} data={analysis.result} onDrilldown={onDrilldown} />}
  </section>;
}

function PivotFields({ slice, spec, edit }: { slice: VisibleSlice; spec: PivotSpec; edit: (spec: PivotSpec) => void }) {
  const t = useMessage();
  const [column, setColumn] = useState<number>();
  const selected = column !== undefined && slice.columnIds.includes(column) ? column : slice.columnIds[0];
  const label = (id: number) => columnLabel(slice, id, t('Column'));
  const canAdd = (zone: typeof zones[number]['key'], column?: number) => column !== undefined && slice.columnIds.includes(column)
    && spec[zone].length < pivotLimits[zone] && (zone === 'measures' || !spec[zone].includes(column));

  function add(zone: typeof zones[number]['key'], column?: number) {
    if (column === undefined || !canAdd(zone, column)) return;
    if (zone === 'measures') edit({ ...spec, measures: [...spec.measures, { column, aggregate: 'count' }] });
    else edit({ ...spec, [zone]: [...spec[zone], column] });
  }

  return <div className="pivot-fields">
    <div className="pivot-field-picker">
      <div className="pivot-available" role="group" aria-label={t('Available pivot fields')}>
        {slice.columnIds.map(id => <button type="button" key={id} className="quiet-button" aria-pressed={selected === id}
          draggable onDragStart={event => { event.dataTransfer.effectAllowed = 'copy'; event.dataTransfer.setData('application/x-rowquill-column', String(id)); }}
          onClick={() => setColumn(id)}>{label(id)}</button>)}
      </div>
      <button type="button" className="quiet-button" onClick={() => edit(defaultPivotSpec(slice))}>{t('Reset pivot')}</button>
    </div>
    <div className="pivot-zones">{zones.map(zone => <fieldset key={zone.key}
      onDragOver={event => { if (event.dataTransfer.types.includes('application/x-rowquill-column')) event.preventDefault(); }}
      onDrop={event => {
        const column = event.dataTransfer.getData('application/x-rowquill-column');
        if (column === '') return;
        event.preventDefault();
        add(zone.key, Number(column));
      }}>
      <legend>{t(zone.label)}</legend>
      {zone.key === 'measures' ? spec.measures.map((measure, index) => <div className="pivot-field" key={index}>
        <label>{label(measure.column)} <select aria-label={t('Aggregation for {column}').replace('{column}', label(measure.column))}
          value={measure.aggregate} onChange={event => edit({ ...spec, measures: spec.measures.map((item, position) => position === index
            ? { ...item, aggregate: event.target.value as Aggregate } : item) })}>
          {aggregates.map(aggregate => <option key={aggregate} value={aggregate}>{aggregate.toUpperCase()}</option>)}
        </select></label>
        <RemoveField label={label(measure.column)} remove={() => edit({ ...spec, measures: spec.measures.filter((_, position) => position !== index) })} />
      </div>) : spec[zone.key].map(id => <div className="pivot-field" key={id}>
        <span>{label(id)}</span><RemoveField label={label(id)} remove={() => edit({ ...spec, [zone.key]: spec[zone.key].filter(value => value !== id) })} />
      </div>)}
      <button className="quiet-button" type="button" disabled={!canAdd(zone.key, selected)} onClick={() => add(zone.key, selected)}>{t(zone.add)}</button>
    </fieldset>)}</div>
  </div>;
}

function RemoveField({ label, remove }: { label: string; remove: () => void }) {
  const t = useMessage();
  return <button type="button" className="quiet-button pivot-remove" aria-label={t('Remove {field}').replace('{field}', label)} onClick={remove}>×</button>;
}

const rowPageSize = 30;
const columnPageSize = 6;

function PivotTable({ slice, spec, data, onDrilldown }: { slice: VisibleSlice; spec: PivotSpec; data: PivotData; onDrilldown?: Drilldown }) {
  const t = useMessage();
  const [rowPage, setRowPage] = useState(0);
  const [columnPage, setColumnPage] = useState(0);
  const label = (id: number) => columnLabel(slice, id, t('Column'));
  const measureNames = spec.measures.map(({ column, aggregate }) => `${aggregate.toUpperCase()} (${label(column)})`);
  const rowStart = rowPage * rowPageSize, columnStart = columnPage * columnPageSize;
  const rowGroups = data.rows.slice(rowStart, rowStart + rowPageSize);
  const columnGroups = data.columns.slice(columnStart, columnStart + columnPageSize);
  const rowTitle = spec.rows.length ? spec.rows.map(label).join(' / ') : t('All rows');
  const totals = t('Total');
  const tupleLabel = (values: readonly Dimension[]) => values.map(dimensionLabel).join(' / ');
  const hasRows = spec.rows.length > 0, hasColumns = spec.columns.length > 0;

  function cells(values: (string | null)[] | undefined, row?: Dimension[], column?: Dimension[], populated = true) {
    const filters = [...row?.map((value, index) => ({ column: spec.rows[index], value })) ?? [],
      ...column?.map((value, index) => ({ column: spec.columns[index], value })) ?? []];
    return spec.measures.map(({ aggregate }, index) => {
      const value = values?.[index] ?? (aggregate === 'count' ? '0' : '—');
      return <td key={index} className="analysis-number">{onDrilldown && populated && filters.length
        ? <button type="button" className="analysis-value" title={t('Open matching rows')}
          aria-label={`${t('Open matching rows')} · ${tupleLabel(row ?? []) || totals} · ${tupleLabel(column ?? []) || totals} · ${measureNames[index]} · ${value}`}
          onClick={() => onDrilldown(filters)}>{value}</button> : value}</td>;
    });
  }

  const headers = () => measureNames.map((name, index) => <th scope="col" key={index}>{name}</th>);
  return <>
    {(data.rows.length > rowPageSize || data.columns.length > columnPageSize) && <div className="analysis-controls pivot-pages">
      {data.rows.length > rowPageSize && <PivotPage label={t('Pivot row groups')} page={rowPage} pageSize={rowPageSize} count={data.rows.length} change={setRowPage} />}
      {data.columns.length > columnPageSize && <PivotPage label={t('Pivot column groups')} page={columnPage} pageSize={columnPageSize} count={data.columns.length} change={setColumnPage} />}
    </div>}
    <div className="analysis-table" tabIndex={0}>
      <table aria-label={t('Pivot table')}>
        <thead>
          {hasColumns && <tr><th rowSpan={2} scope="col">{rowTitle}</th>
            {columnGroups.map((group, index) => <th key={index} scope="colgroup" colSpan={measureNames.length}>{tupleLabel(group)}</th>)}
            <th scope="colgroup" colSpan={measureNames.length}>{totals}</th></tr>}
          <tr>{!hasColumns && <th scope="col">{rowTitle}</th>}
            {columnGroups.map((_, index) => <Fragment key={index}>{headers()}</Fragment>)}{hasColumns && headers()}</tr>
        </thead>
        <tbody>{rowGroups.map((row, index) => <tr key={index}>
          <th scope="row">{hasRows ? tupleLabel(row) : t('All rows')}</th>
          {columnGroups.map((column, columnIndex) => {
            const values = data.cells.get((rowStart + index) * data.columns.length + columnStart + columnIndex);
            return <Fragment key={columnIndex}>{cells(values, row, column, !!values)}</Fragment>;
          })}
          {hasColumns && cells(data.rowTotals[rowStart + index], row)}
        </tr>)}</tbody>
        {hasRows && <tfoot><tr><th scope="row">{t('Grand total')}</th>
          {columnGroups.map((column, index) => <Fragment key={index}>{cells(data.columnTotals[columnStart + index], undefined, column)}</Fragment>)}
          {hasColumns && cells(data.grandTotal)}
        </tr></tfoot>}
      </table>
    </div>
  </>;
}

function PivotPage({ label, page, pageSize, count, change }: { label: string; page: number; pageSize: number; count: number; change: (page: number) => void }) {
  const t = useMessage();
  return <div role="group" aria-label={label}>
    <button type="button" className="quiet-button" disabled={!page} onClick={() => change(page - 1)}>{t('Previous')}</button>
    <span>{(page * pageSize + 1).toLocaleString()}–{Math.min((page + 1) * pageSize, count).toLocaleString()} / {count.toLocaleString()}</span>
    <button type="button" className="quiet-button" disabled={(page + 1) * pageSize >= count} onClick={() => change(page + 1)}>{t('Next')}</button>
  </div>;
}
