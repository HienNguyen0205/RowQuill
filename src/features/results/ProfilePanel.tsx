import { useMemo, useState } from 'react';
import { useMessage } from '../../app/strings';
import { AnalysisProgress, AnalysisScope, ColumnSelect, dimensionLabel } from './AnalysisControls';
import type { Dimension, Drilldown } from './analysisData';
import type { VisibleSlice } from './gridModel';
import { useAnalysis } from './useAnalysis';

export function ProfilePanel({ slice, loadedRows, onDrilldown }: { slice: VisibleSlice; loadedRows: number; onDrilldown?: Drilldown }) {
  const t = useMessage();
  const [selected, setSelected] = useState<number>();
  const column = selected !== undefined && slice.columnIds.includes(selected) ? selected : slice.columnIds[0];
  const job = useMemo(() => ({ kind: 'profile' as const, column }), [column]);
  const analysis = useAnalysis(slice, job);
  const result = analysis.status === 'ready' ? analysis.result : undefined;
  const drill = (value: Dimension, label: string) => onDrilldown ? <button type="button" className="analysis-value"
    aria-label={`${t('Open matching rows')} · ${dimensionLabel(value)}`} onClick={() => onDrilldown([{ column, value }])}>{label}</button> : label;
  const histogramMax = Math.max(1, ...result?.histogram.map(bin => bin.count) ?? []);
  return <section className="analysis-view profile-view" aria-label={t('Profile')}>
    <AnalysisScope slice={slice} loadedRows={loadedRows} />
    <div className="analysis-controls"><ColumnSelect slice={slice} label={t('Profile column')} value={column} onChange={setSelected} /></div>
    {column === undefined || !slice.rowIds.length ? <p className="analysis-message" role="status">{t('No rows to profile. Choose a column or clear the filters.')}</p>
      : analysis.status !== 'ready' ? <AnalysisProgress {...analysis} /> : result && <>
        <dl className="profile-summary">
          <div><dt>NULL</dt><dd>{result.nulls > 0 ? drill(null, result.nulls.toLocaleString()) : '0'}</dd></div>
          <div><dt>{t('Distinct values')}</dt><dd>{result.distinct.toLocaleString()}</dd></div>
          <div><dt>{t('Repeated values')}</dt><dd>{result.duplicates.toLocaleString()}</dd></div>
          <div><dt>{t('Minimum')}</dt><dd>{result.min === undefined ? '—' : dimensionLabel(result.min)}</dd></div>
          <div><dt>{t('Maximum')}</dt><dd>{result.max === undefined ? '—' : dimensionLabel(result.max)}</dd></div>
        </dl>
        {result.excluded > 0 && <p className="analysis-scope">{t('{count} masked or binary values skipped').replace('{count}', result.excluded.toLocaleString())}</p>}
        <div className="profile-tables">
          <div className="analysis-table" tabIndex={0}>
            <table>
              <caption>{t('Top 10 values')}</caption>
              <thead><tr><th scope="col">{t('Value')}</th><th scope="col">{'COUNT'}</th></tr></thead>
              <tbody>{result.top.map(({ value, count }) => <tr key={value}><th scope="row">{drill(value, dimensionLabel(value))}</th>
                <td className="analysis-number">{count.toLocaleString()}</td></tr>)}</tbody>
            </table>
            {!result.top.length && <p>{t('No distinct values.')}</p>}
          </div>
          {result.histogram.length > 0 && <div className="analysis-table" tabIndex={0}>
            <table>
              <caption>{t('Numeric histogram')}</caption>
              <thead><tr><th scope="col">{t('Range')}</th><th scope="col">{'COUNT'}</th></tr></thead>
              <tbody>{result.histogram.map(({ start, end, count, inclusiveEnd }, index) => <tr key={index}>
                <th scope="row">{start === end ? start : `[${start}, ${end}${inclusiveEnd ? ']' : ')'}`}</th>
                <td className="profile-histogram"><span aria-hidden="true" style={{ width: `${count * 100 / histogramMax}%` }} />{count.toLocaleString()}</td>
              </tr>)}</tbody>
            </table>
          </div>}
        </div>
        {result.fences && <section className="profile-outliers" aria-label={t('Potential outliers')}>
          <h3>{t('Potential outliers')}</h3>
          <p>{t('Review values outside {lower}–{upper} (1.5 × IQR).').replace('{lower}', result.fences.lower).replace('{upper}', result.fences.upper)}</p>
          {result.outliers.length ? <ul>{result.outliers.map(value => <li key={value}>{drill(value, value)}</li>)}</ul> : <p>{t('No potential outliers found.')}</p>}
        </section>}
      </>}
  </section>;
}
