import { Workflow } from 'lucide-react';
import type { ExplainPlan, PlanNode } from '../../ipc/contracts';
import { TableDialog } from '../table/EditDiff';
import { useMessage } from '../../app/strings';

function PlanBranch({ node, depth = 0 }: { node: PlanNode; depth?: number }) {
  return <details open={depth < 2} className="plan-node">
    <summary><strong>{node.nodeType}</strong>{node.relationName && <code>{node.relationName}</code>}{node.indexName && <code>{node.indexName}</code>}
      {node.planRows != null && <span>{node.planRows} estimated{node.actualRows != null ? ` · ${node.actualRows} actual` : ''}</span>}
      {node.totalCost != null && <span>Cost {node.startupCost ?? 0}–{node.totalCost}</span>}
      {node.actualTotalTime != null && <span>{node.actualTotalTime} ms{node.actualLoops != null ? ` × ${node.actualLoops}` : ''}</span>}</summary>
    {node.children.map((child, index) => <PlanBranch key={index} node={child} depth={depth + 1} />)}
  </details>;
}

export function ExplainPanel({ plan }: { plan: ExplainPlan }) {
  const t = useMessage();
  return <section className="plan-panel" aria-label={t('Execution plan')} tabIndex={0}>
    <header><Workflow size={16} /><strong>{t(plan.analyzed ? 'Execution plan with actuals' : 'Estimated execution plan')}</strong>
      {plan.planningTime != null && <span>{plan.planningTime} ms planning</span>}{plan.executionTime != null && <span>{plan.executionTime} ms execution</span>}</header>
    <PlanBranch node={plan.root} />
  </section>;
}

export function ExplainConfirmation({ sql, onCancel, onConfirm }: { sql: string; onCancel: () => void; onConfirm: () => void }) {
  const t = useMessage();
  return <TableDialog title={t('Execute EXPLAIN ANALYZE?')} description={t('The database will run the statement. Writes and other side effects can take effect.')} onClose={onCancel}>
    <div className="table-dialog-content"><pre className="plan-sql">{sql}</pre></div>
    <footer className="dialog-footer"><button className="quiet-button" data-autofocus onClick={onCancel}>{t('Cancel')}</button><button className="primary-button" onClick={onConfirm}>{t('Execute with ANALYZE')}</button></footer>
  </TableDialog>;
}
