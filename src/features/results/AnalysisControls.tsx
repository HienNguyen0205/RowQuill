import { useMessage } from '../../app/strings';
import type { Dimension } from './analysisData';
import type { VisibleSlice } from './gridModel';
import './analysis.css';

export function dimensionLabel(value: Dimension) {
  if (value === '') return "''";
  if (value === 'NULL') return '"NULL"';
  return value ?? 'NULL';
}

export function columnLabel(slice: VisibleSlice, id: number, unnamed: string) {
  return slice.columns.find(column => column.id === id)?.label || `${unnamed} ${id + 1}`;
}

export function ColumnSelect({ slice, label, value, onChange, optional = false }: {
  slice: VisibleSlice; label: string; value?: number; onChange: (value?: number) => void; optional?: boolean;
}) {
  const t = useMessage();
  const selected = value !== undefined && slice.columnIds.includes(value);
  return <label>{label}
    <select value={selected ? String(value) : ''} onChange={event => onChange(event.target.value === '' ? undefined : Number(event.target.value))}>
      {(optional || !selected) && <option value="" disabled={!optional}>{t(optional ? 'None' : 'Choose a column')}</option>}
      {slice.columnIds.map(id => <option key={id} value={id}>{columnLabel(slice, id, t('Column'))}</option>)}
    </select>
  </label>;
}

export function AnalysisScope({ slice, loadedRows }: { slice: VisibleSlice; loadedRows?: number }) {
  const t = useMessage();
  return <p className="analysis-scope">
    {t('{filtered} filtered rows · {loaded} loaded rows').replace('{filtered}', slice.rowIds.length.toLocaleString())
      .replace('{loaded}', (loadedRows ?? slice.rowIds.length).toLocaleString())}
    {slice.scope === 'page' && <> · {t('Current table page')}</>}
    {slice.truncated && <> · <span className="notice-warning">{t('Truncated')}</span></>}
  </p>;
}

export function AnalysisProgress({ status, cancel, restart }: { status: 'pending' | 'cancelled' | 'failed'; cancel: () => void; restart: () => void }) {
  const t = useMessage();
  return <div className="analysis-progress">
    <span role={status === 'failed' ? 'alert' : 'status'}>{t(status === 'pending' ? 'Analyzing rows…' : status === 'failed' ? 'Analysis could not finish.' : 'Analysis cancelled.')}</span>
    <button type="button" className="quiet-button" onClick={status === 'pending' ? cancel : restart}>{t(status === 'pending' ? 'Cancel' : 'Retry')}</button>
  </div>;
}
