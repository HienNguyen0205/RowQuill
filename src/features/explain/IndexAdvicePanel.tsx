import { useEffect, useRef, useState } from 'react';
import { useMessage } from '../../app/strings';
import { errorMessage } from '../../ipc/contracts';
import { advisePlanIndexes, openIndexAdviceDraft, type AdviceReport, type AdviceRequest } from '../../ipc/designAdvice';

export type OpenIndexDraft = (connectionId: string, title: string, sql: string) => void;

export function IndexAdvicePanel({ request, editorSql, onDraft }: {
  request: AdviceRequest; editorSql?: string; onDraft: OpenIndexDraft;
}) {
  const t = useMessage();
  const [report, setReport] = useState<AdviceReport>();
  const [loading, setLoading] = useState(true);
  const [drafting, setDrafting] = useState(false);
  const [error, setError] = useState('');
  const [refresh, setRefresh] = useState(0);
  const generation = useRef(0);
  const { connectionId, engine, sql, plan: { root } } = request;

  useEffect(() => {
    const id = ++generation.current;
    setReport(undefined); setLoading(true); setDrafting(false); setError('');
    void advisePlanIndexes({ connectionId, engine, sql, plan: { root } }).then(result => {
      if (generation.current === id) setReport(result);
    }).catch(issue => {
      if (generation.current === id) setError(errorMessage(issue));
    }).finally(() => {
      if (generation.current === id) setLoading(false);
    });
    return () => { generation.current++; };
  }, [connectionId, engine, sql, root, refresh]);

  async function draft(title: string, candidate: string) {
    const id = generation.current;
    setDrafting(true); setError('');
    try {
      const text = await openIndexAdviceDraft(request, candidate);
      if (generation.current === id) onDraft(connectionId, `${t('Index draft')} · ${title}`, text);
    } catch (issue) {
      if (generation.current === id) {
        setError(errorMessage(issue));
        if ((issue as { code?: string } | null)?.code === 'index_advice_stale') setReport(undefined);
      }
    } finally {
      if (generation.current === id) setDrafting(false);
    }
  }

  const trim = (value: string) => value.trim().replace(/;$/, '').trimEnd();
  return <section className="index-advice" aria-label={t('Index advice')}>
    <div className="plan-tools">
      <button className="quiet-button" disabled={loading || drafting} onClick={() => setRefresh(value => value + 1)}>{t('Refresh advice')}</button>
    </div>
    {editorSql !== undefined && trim(editorSql) !== trim(sql) && <p className="notice-warning">
      {t('The selected plan uses different SQL from the editor. Advice is based on the selected plan.')}
    </p>}
    <details><summary>{t('SQL used by the selected plan')}</summary><pre className="plan-sql">{sql}</pre></details>
    {loading && <p role="status">{t('Reading index metadata…')}</p>}
    {error && <p role="alert" className="notice-error">{error}</p>}
    {report && <>
      {report.limitations.length > 0 && <ul>{report.limitations.map((reason, index) => <li key={index}>{t(reason)}</li>)}</ul>}
      {report.candidates.length === 0 && <p>{t('No index candidates for this plan.')}</p>}
      {report.candidates.map(item => <article key={item.sql} className="index-candidate">
        <h4>{item.table.schema}.{item.table.name} ({item.columns.join(', ')})</h4>
        <p><strong>{t('Scan evidence')}</strong> · {item.scan}{item.totalCost != null && ` · ${t('Cost')} ${item.totalCost}`}</p>
        <ul>{item.predicateColumns.map(predicate => <li key={predicate.column}>{t(predicate.kind)} · <code>{predicate.column}</code></li>)}</ul>
        <details><summary>{t('Existing indexes')}</summary>
          {item.indexes.length > 0 ? <ul>{item.indexes.map(index => <li key={index.name}>
            <code>{index.name}</code> ({index.columns.map(column => column || '…').join(', ')}){!index.simple && ` · ${t('Nonstandard index')}`}
          </li>)}</ul> : <p>{t('No existing indexes found.')}</p>}
        </details>
        <p>{t(item.benefit)}</p><p>{t(item.writeCost)}</p>
        <pre className="plan-sql" tabIndex={0} aria-label={t('Index SQL')}>{item.sql}</pre>
        <button className="primary-button" disabled={drafting} onClick={() => void draft(item.table.name, item.sql)}>{t('Open index draft')}</button>
      </article>)}
      {report.candidates.length > 0 && <p className="advice-hint">{t('Save the baseline plan and use Compare with after explaining the query again.')}</p>}
    </>}
  </section>;
}
