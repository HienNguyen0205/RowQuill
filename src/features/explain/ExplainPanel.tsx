import { Workflow } from 'lucide-react';
import { useEffect, useState } from 'react';
import { errorMessage, type ExplainPlan, type NewPlan, type PlanNode, type PlanSummary, type SavedPlan } from '../../ipc/contracts';
import * as ipc from '../../ipc/client';
import { PlanComparison } from './PlanComparison';
import { IndexAdvicePanel, type OpenIndexDraft } from './IndexAdvicePanel';
import { TableDialog } from '../table/EditDiff';
import { useMessage } from '../../app/strings';

function PlanBranch({ node, depth = 0 }: { node: PlanNode; depth?: number }) {
  const t = useMessage();
  return <details open={depth < 2} className="plan-node">
    <summary><strong>{node.nodeType}</strong>{node.relationName && <code>{node.relationName}</code>}{node.indexName && <code>{node.indexName}</code>}
      {node.planRows != null && <span>{t('{count} estimated').replace('{count}', String(node.planRows))}{node.actualRows != null && ` · ${t('{count} actual').replace('{count}', String(node.actualRows))}`}</span>}
      {node.totalCost != null && <span>{t('Cost')} {node.startupCost ?? 0}–{node.totalCost}</span>}
      {node.actualTotalTime != null && <span>{node.actualTotalTime} ms{node.actualLoops != null ? ` × ${node.actualLoops}` : ''}</span>}</summary>
    {node.children.map((child, index) => <PlanBranch key={index} node={child} depth={depth + 1} />)}
  </details>;
}

type PlanSource = Omit<NewPlan, 'plan'>;

function PlanHistory({ plan, source, editorSql, onIndexDraft }: {
  plan: ExplainPlan; source: PlanSource; editorSql?: string; onIndexDraft?: OpenIndexDraft;
}) {
  const t = useMessage();
  const [plans, setPlans] = useState<PlanSummary[]>([]);
  const [selected, setSelected] = useState<SavedPlan>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [lastSave, setLastSave] = useState<{ id: number; plan: ExplainPlan }>();
  const [advice, setAdvice] = useState(false);
  const { connectionId, engine } = source;

  useEffect(() => {
    let active = true;
    ipc.listPlans(connectionId, engine).then(items => {
      if (active) setPlans(items);
    }).catch(problem => { if (active) setError(errorMessage(problem)); });
    return () => { active = false; };
  }, [connectionId, engine, lastSave]);

  async function perform(action: () => Promise<void>) {
    setBusy(true);
    setError('');
    try { await action(); }
    catch (problem) { setError(errorMessage(problem)); }
    finally { setBusy(false); }
  }

  async function save() {
    const { sessionStatus: _, ...snapshot } = plan;
    const id = await ipc.savePlan({ ...source, plan: snapshot });
    setLastSave({ id, plan });
  }

  async function remove() {
    if (!selected) return;
    await ipc.deletePlan(selected.id);
    setPlans(items => items.filter(item => item.id !== selected.id));
    setSelected(undefined);
  }

  return <>
    <div className="plan-tools">
      <button className="quiet-button" disabled={busy} onClick={() => void perform(save)}>{t('Save plan')}</button>
      <label>{t('Compare with')}
        <select aria-label={t('Compare with')} value={selected?.id ?? ''} disabled={busy || !plans.length} onChange={event => {
          const id = event.target.value;
          void perform(async () => setSelected(id ? await ipc.loadPlan(Number(id)) : undefined));
        }}>
          <option value="">{t('Current plan only')}</option>
          {plans.map(item => <option key={item.id} value={item.id}>
            {new Date(item.createdAt).toLocaleString()} · {item.connectionLabel} · {Array.from(item.sql).slice(0, 80).join('')}
          </option>)}
        </select>
      </label>
      {selected && <button className="quiet-button" disabled={busy} onClick={() => void perform(remove)}>{t('Delete')}</button>}
      {onIndexDraft && <button className="quiet-button" aria-pressed={advice} onClick={() => setAdvice(value => !value)}>{t('Advice')}</button>}
      {lastSave?.plan === plan && !error && plans.some(item => item.id === lastSave.id) && <span role="status">{t('Plan saved.')}</span>}
    </div>
    {error && <p role="alert" className="notice-error">{error}</p>}
    {advice && onIndexDraft
      ? <IndexAdvicePanel request={{ connectionId, engine, sql: selected?.sql ?? source.sql, plan: selected?.plan ?? plan }} editorSql={editorSql} onDraft={onIndexDraft} />
      : selected ? <PlanComparison plan={plan} saved={selected} sql={source.sql} /> : <PlanBranch node={plan.root} />}
  </>;
}

export function ExplainPanel({ plan, source, editorSql, onIndexDraft }: {
  plan: ExplainPlan; source?: PlanSource; editorSql?: string; onIndexDraft?: OpenIndexDraft;
}) {
  const t = useMessage();
  return <section className="plan-panel" aria-label={t('Execution plan')} tabIndex={0}>
    <header><Workflow size={16} /><strong>{t(plan.analyzed ? 'Execution plan with actuals' : 'Estimated execution plan')}</strong>
      {plan.planningTime != null && <span>{t('{time} ms planning').replace('{time}', String(plan.planningTime))}</span>}{plan.executionTime != null && <span>{t('{time} ms execution').replace('{time}', String(plan.executionTime))}</span>}</header>
    {source ? <PlanHistory key={`${source.connectionId}:${source.engine}`} plan={plan} source={source} editorSql={editorSql} onIndexDraft={onIndexDraft} /> : <PlanBranch node={plan.root} />}
  </section>;
}

export function ExplainConfirmation({ sql, onCancel, onConfirm }: { sql: string; onCancel: () => void; onConfirm: () => void }) {
  const t = useMessage();
  return <TableDialog title={t('Execute EXPLAIN ANALYZE?')} description={t('The database will run the statement. Writes and other side effects can take effect.')} onClose={onCancel}>
    <div className="table-dialog-content"><pre className="plan-sql">{sql}</pre></div>
    <footer className="dialog-footer"><button className="quiet-button" data-autofocus onClick={onCancel}>{t('Cancel')}</button><button className="primary-button" onClick={onConfirm}>{t('Execute with ANALYZE')}</button></footer>
  </TableDialog>;
}
