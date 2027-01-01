import { GitCompareArrows, X } from 'lucide-react';
import { useEffect, useId, useRef, type ReactNode } from 'react';
import { errorMessage, type EditOperation, type EditReport, type TablePage } from '../../ipc/contracts';
import { useMessage } from '../../app/strings';

export interface PendingEdit { row: number; operation: EditOperation }

export function TableDialog({ title, description, onClose, busy, className = '', icon, children, onKeyDown }: {
  title: string; description?: string; onClose: () => void; busy?: boolean; className?: string; icon?: ReactNode; children: ReactNode;
  onKeyDown?: React.KeyboardEventHandler<HTMLDialogElement>;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const t = useMessage();
  const id = useId();
  useEffect(() => {
    const dialog = ref.current;
    const previous = document.activeElement;
    if (dialog?.showModal) dialog.showModal();
    else dialog?.setAttribute('open', '');
    dialog?.querySelector<HTMLElement>('[data-autofocus]')?.focus();
    return () => { dialog?.close?.(); if (previous instanceof HTMLElement) previous.focus(); };
  }, []);
  return <dialog ref={ref} aria-labelledby={id} className={`connection-dialog table-dialog ${className}`} onKeyDown={onKeyDown} onCancel={event => {
    if (event.target !== event.currentTarget) return;
    event.preventDefault(); if (!busy) onClose();
  }}>
    <header className="dialog-header"><span className="section-icon">{icon ?? <GitCompareArrows size={18} />}</span><div><h2 id={id}>{t(title)}</h2>{description && <p>{t(description)}</p>}</div><button className="icon-button" aria-label={t('Close')} disabled={busy} onClick={onClose}><X size={16} /></button></header>
    {children}
  </dialog>;
}

export function EditDiff({ page, changes, report, applying, onClose, onApply, onDiscard }: {
  page: TablePage; changes: PendingEdit[]; report?: EditReport; applying: boolean;
  onClose: () => void; onApply: () => void; onDiscard: () => void;
}) {
  const t = useMessage();
  const showValue = (value: string | null | undefined) => value === undefined ? t('Default') : value === null ? 'NULL' : value === '' ? t('Empty string') : value;
  return <TableDialog title="Review table changes" description={`${page.table.object.schema}.${page.table.object.name} · ${t('Changes apply in one transaction')}`} onClose={onClose} busy={applying}>
    <div className="table-dialog-content diff-list">
      {report?.error && <p className="notice-error" role="alert">{report.operationIndex == null ? '' : `#${report.operationIndex + 1} · `}{errorMessage(report.error)}</p>}
      {changes.map(({ row, operation }, index) => <article key={row} className={index === report?.operationIndex ? 'diff-entry diff-error' : 'diff-entry'}>
        <header><strong>{t(operation.kind === 'insert' ? 'Insert row' : operation.kind === 'delete' ? 'Delete row' : 'Update row')}</strong>
          {operation.kind !== 'insert' && <code>{page.table.endpoint.path
            ? [`rowid = ${operation.identity.originalPk[0]}`, ...page.table.primaryKey.map(key =>
              `${key} = ${showValue(page.rows[row]?.cells[page.table.columns.findIndex(column => column.name === key)])}`)].join(' · ')
            : operation.identity.originalPk.join(' · ')}</code>}</header>
        {operation.kind !== 'delete' && <dl>{Object.entries(operation.values).map(([column, value]) => <div key={column}>
          <dt>{column}</dt><dd>{operation.kind === 'update' && <del>{showValue(page.rows[row]?.cells[page.table.columns.findIndex(field => field.name === column)])}</del>}<ins>{showValue(value)}</ins></dd>
        </div>)}</dl>}
        {operation.kind === 'insert' && !Object.keys(operation.values).length && <p>{t('Use column defaults')}</p>}
      </article>)}
    </div>
    <footer className="dialog-footer"><button className="quiet-button" disabled={applying} onClick={onDiscard}>{t('Discard all')}</button><div>
      <button className="quiet-button" data-autofocus disabled={applying} onClick={onClose}>{t('Keep editing')}</button>
      <button className="primary-button" disabled={applying || report?.status === 'unknown' || report?.status === 'conflict'} onClick={onApply}>{t(applying ? 'Applying…' : 'Apply transaction')}</button>
    </div></footer>
  </TableDialog>;
}
