import { useEffect, useState } from 'react';
import { ShieldAlert } from 'lucide-react';
import { useMessage } from '../../app/strings';
import type { ImpactCount, ImpactLimitation, ProductionQueryRisk, WriteReview } from '../../ipc/contracts';
import { TableDialog } from '../table/EditDiff';
import './impactPreview.css';

const riskLabels: Record<ProductionQueryRisk, string> = {
  updateWithoutWhere: 'UPDATE without WHERE',
  deleteWithoutWhere: 'DELETE without WHERE',
  drop: 'DROP',
  truncate: 'TRUNCATE',
  unverified: 'SQL could not be checked for destructive statements',
};

const limitationLabels: Record<ImpactLimitation, string> = {
  unpredictableSql: 'The statement scope or expressions could not be previewed safely.',
  unsafeTable: 'The selected table could not be verified for a safe preview.',
  cannotRead: 'The database did not allow the preview read.',
  timeout: 'The preview read reached its time limit.',
  triggersOrCascades: 'Triggers, cascades or automatic columns can change the outcome. Their effects are unknown.',
  sampleColumnsLimited: 'The sample shows the first 32 columns.',
  sampleUnavailable: 'The database did not return a row sample.',
};

function countLabel(count: ImpactCount, t: ReturnType<typeof useMessage>) {
  const formatted = count.kind === 'unknown' ? '' : formatCount(count.value);
  switch (count.kind) {
    case 'exact': return t('{count} rows matched at preview time').replace('{count}', formatted);
    case 'lowerBound': return t('At least {count} rows matched').replace('{count}', formatted);
    case 'estimate': return t('Approximately {count} rows match').replace('{count}', formatted);
    case 'unknown': return t('Matched row count is unknown');
  }
}

function formatCount(value: string) {
  return new Intl.NumberFormat(document.documentElement.lang || undefined).format(BigInt(value));
}

export function ImpactPreview({ review, target, scope, onClose, onConfirm }: {
  review: WriteReview;
  target: string;
  scope: string;
  onClose(): void;
  onConfirm(): void;
}) {
  const t = useMessage();
  const [deadline] = useState(() => performance.now() + review.expiresInMs);
  const [expired, setExpired] = useState(false);
  useEffect(() => {
    const timer = window.setTimeout(() => setExpired(true), Math.max(0, deadline - performance.now()));
    return () => window.clearTimeout(timer);
  }, [deadline]);
  const { impact, threshold, guardWarning, reasons } = review;
  const proposed = impact.rows.some(row => row.proposed !== null);
  return <TableDialog className="impact-preview" title="Review write" icon={<ShieldAlert size={18} />} onClose={onClose}>
    <div className="table-dialog-content impact-preview-content">
      <p className="impact-target">{target} · {t(scope)}</p>
      <p>{countLabel(impact.count, t)}</p>
      {threshold !== null && <p>{t('Affected rows threshold {count}').replace('{count}', formatCount(threshold))}</p>}
      {guardWarning && <p className="notice-error" role="alert">{impact.count.kind === 'exact' ||
        impact.count.kind === 'lowerBound' && threshold !== null && BigInt(impact.count.value) > BigInt(threshold)
        ? t('Matched rows exceed the configured threshold.')
        : t('The preview could not verify that matched rows are within the threshold.')}</p>}
      {reasons.length > 0 && <ul className="impact-reasons">{reasons.map(reason => <li key={reason}>{t(riskLabels[reason])}</li>)}</ul>}
      {impact.limitations.length > 0 && <ul className="impact-reasons">{impact.limitations.map(reason => <li key={reason}>{t(limitationLabels[reason])}</li>)}</ul>}
      {impact.changedColumns.length > 0 && <p>{t('Columns set by this UPDATE')}{' '}
        {impact.changedColumns.map(column => <code key={column}>{column}</code>)}</p>}
      {impact.rows.length > 0 && <div className="impact-sample" role="region" aria-label={t('Affected row sample')} tabIndex={0}>
        <table>
          <caption>{impact.operation === 'delete'
            ? t('{count} sample rows that would be deleted').replace('{count}', String(impact.rows.length))
            : t('{count} sample rows before UPDATE').replace('{count}', String(impact.rows.length))}</caption>
          <thead><tr>{impact.columns.map(column => <th scope="col" key={column}>{column}</th>)}
            {proposed && impact.changedColumns.map(column => <th key={`proposed-${column}`} scope="col">
              {t('Proposed {column}').replace('{column}', column)}
            </th>)}</tr></thead>
          <tbody>{impact.rows.map((row, index) => <tr key={index}>
            {[...row.before, ...(row.proposed ?? [])].map((value, column) => <td key={column}>{value ?? 'NULL'}</td>)}
          </tr>)}</tbody>
        </table>
      </div>}
      {impact.rows.length > 0 && <p>{t('Long values in the sample are shown as an ellipsis.')}</p>}
      <p>{t('Data can change between the preview read and execution.')}</p>
      {expired && <p role="status" className="notice-error">{t('This review expired. Run the SQL again to get a new review.')}</p>}
    </div>
    <footer className="dialog-footer"><div /><div>
      <button type="button" className="quiet-button" data-autofocus onClick={onClose}>{t('Cancel')}</button>
      <button type="button" className="primary-button" disabled={expired} onClick={() => {
        if (performance.now() >= deadline) setExpired(true);
        else onConfirm();
      }}>{t('Run SQL')}</button>
    </div></footer>
  </TableDialog>;
}
