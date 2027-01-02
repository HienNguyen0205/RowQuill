import { useState } from 'react';
import { useMessage } from '../../app/strings';
import type { VisibleSlice } from '../results/gridModel';

export function recordFields(slice: VisibleSlice, row: number) {
  return slice.columns.map(column => ({ ...column, value: slice.cell(row, column.id) }));
}

export function RecordView({ slice, row, move, original, canEdit, edit, inspect, referenceAt }: {
  slice: VisibleSlice;
  row: number;
  move: (offset: number) => void;
  original?: (row: number, column: number) => string | null | undefined;
  canEdit?: (row: number, column: number) => boolean;
  edit?: (row: number, column: number) => void;
  inspect: (column: number) => void;
  referenceAt?: (row: number, column: number) => { label: string; open: () => void } | undefined;
}) {
  const t = useMessage();
  const [filter, setFilter] = useState('');
  const position = slice.rowIds.indexOf(row);
  return <section className="record-view" aria-label={t('Record view')}>
    <header className="json-controls">
      <button type="button" className="quiet-button" disabled={position <= 0} onClick={() => move(-1)}>{t('Previous row')}</button>
      <span aria-live="polite">{position + 1} / {slice.rowIds.length}</span>
      <button type="button" className="quiet-button" disabled={position >= slice.rowIds.length - 1} onClick={() => move(1)}>{t('Next row')}</button>
      <input aria-label={t('Find record field')} placeholder={t('Find record field')} value={filter} onChange={event => setFilter(event.target.value)} />
    </header>
    <dl>{recordFields(slice, row).filter(field => field.label.toLowerCase().includes(filter.trim().toLowerCase())).map(field => {
      const before = original?.(row, field.id);
      const reference = referenceAt?.(row, field.id);
      const masked = field.value !== null && typeof field.value === 'object' && field.value.kind === 'masked';
      const value = field.value && typeof field.value === 'object'
        ? field.value.kind === 'binary' ? t('Binary value') : field.value.display ?? '••••' : field.value;
      return <div key={field.id} className="record-field" onKeyDown={event => {
        if (event.key === 'F4' && reference && !event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey) {
          event.preventDefault();
          if (!event.repeat) reference.open();
        }
      }}>
        <dt>{field.label || t('(Unnamed column)')} {field.typeHint && <small>{field.typeHint}</small>}</dt>
        <dd>
          {before !== undefined && before !== value && (field.value === null || typeof field.value === 'string') && <del>{before ?? 'NULL'}</del>}
          <code aria-label={masked ? t('Masked value') : undefined}>{value === null ? 'NULL' : value === '' ? "''" : value.slice(0, 1000)}</code>
          <div className="json-controls">
            {!masked && canEdit?.(row, field.id) && <button type="button" className="quiet-button" onClick={() => edit?.(row, field.id)}>{t('Edit {name}').replace('{name}', field.label)}</button>}
            <button type="button" className="quiet-button" onClick={() => inspect(field.id)}>{t('Inspect cell')}</button>
            {reference && <button type="button" className="quiet-button" aria-keyshortcuts="F4" onClick={reference.open}>{reference.label}</button>}
          </div>
        </dd>
      </div>;
    })}</dl>
  </section>;
}
