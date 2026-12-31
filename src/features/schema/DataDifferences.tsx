import { useMessage } from '../../app/strings';
import type { DataCell, DataDiff } from '../../ipc/contracts';

const statuses = { added: 'Added', changed: 'Changed', removed: 'Removed', equal: 'Equal' } as const;

export function cell(value: DataCell | undefined) {
  return value === undefined ? '—' : value.value === null ? 'NULL' : value.value === '' ? '""' : value.value;
}

export function DataDifferences({ diff, before = 'Target now', after = 'Source desired' }: { diff: DataDiff; before?: string; after?: string }) {
  const t = useMessage();
  return <section className="data-diff-results">
    <div className="data-diff-summary" role="status">{Object.entries(statuses).map(([key, label]) => <span className={`diff-state ${key}`} key={key}>{diff[key as keyof typeof statuses]} {t(label)}</span>)}</div>
    {diff.added + diff.changed + diff.removed > diff.changes.length && <p className="data-hint">{t('Showing the first 100 changed rows.')}</p>}
    <div className="schema-changes" aria-label={t('Data differences')}>
      {diff.changes.map((change, index) => <details key={index}><summary><span className={`diff-state ${change.kind}`}>{t(statuses[change.kind])}</span>
        <strong>{change.key.map((value, key) => `${diff.primaryKey[key]} = ${cell(value)}`).join(' · ')}</strong></summary>
        <div className="data-table-scroll" tabIndex={0}><table className="tool-table"><thead><tr><th>{t('Column')}</th><th>{t(before)}</th><th>{t(after)}</th></tr></thead>
          <tbody>{diff.columns.map((column, field) => <tr key={field}><th scope="row">{column}</th>
            <td title={change.before?.[field].storage}>{cell(change.before?.[field])}</td><td title={change.after?.[field].storage}>{cell(change.after?.[field])}</td>
          </tr>)}</tbody></table></div>
      </details>)}
      {!diff.changes.length && <p className="tools-empty">{t('No data differences.')}</p>}
    </div>
  </section>;
}
