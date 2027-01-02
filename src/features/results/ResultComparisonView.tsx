import { useMemo, useState } from 'react';
import { useMessage } from '../../app/strings';
import { DataDifferences } from '../schema/DataDifferences';
import { comparableColumns, compareResults, suggestedKey, type ResultSnapshot } from './compareResults';

export function ResultComparisonView({ before, after }: { before: ResultSnapshot; after: ResultSnapshot }) {
  const t = useMessage();
  const [key, setKey] = useState(() => suggestedKey(before, after));
  const columns = comparableColumns(before, after);
  const comparison = useMemo(() => compareResults(before, after, key), [before, after, key]);
  return <section className="result-comparison" aria-label={t('Compare results')}>
    <div className="comparison-options">
      <label>{t('Match rows by')} <select aria-label={t('Match rows by')} value={key[0] ?? ''} onChange={event => setKey(event.target.value ? [Number(event.target.value)] : [])}>
        <option value="">{t('Whole rows')}</option>
        {columns.map(({ name, before }, index) => <option key={index} value={index}>{before + 1} · {name}</option>)}
      </select></label>
      <span>{t('Row order is not compared.')}</span>
      {!!(before.masked?.length || after.masked?.length) && <strong className="notice-warning">{t('Masked columns are excluded from comparison.')}</strong>}
      {(before.truncated || after.truncated) && <strong className="notice-warning">{t('Only the loaded rows are compared.')}</strong>}
      {(before.shortenedBinary || after.shortenedBinary) && <strong className="notice-warning">{t('Some binary values are shortened. Only their previews are compared.')}</strong>}
    </div>
    {comparison === 'duplicateKey' ? <p role="alert">{t('This column repeats. Choose another column or compare whole rows.')}</p>
      : comparison === 'noSharedColumns' ? <p>{t('No shared columns.')}</p>
      : <>
        {!!comparison.onlyBefore.length && <p>{t('Only in pinned result')} · {comparison.onlyBefore.join(', ')}</p>}
        {!!comparison.onlyAfter.length && <p>{t('Only in current result')} · {comparison.onlyAfter.join(', ')}</p>}
        <DataDifferences diff={comparison.diff} before="Pinned" after="Current" />
      </>}
  </section>;
}
