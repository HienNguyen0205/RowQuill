import { useMemo } from 'react';
import { useMessage } from '../../app/strings';
import type { ExplainPlan, PlanNode, SavedPlan } from '../../ipc/contracts';
import { comparePlans, planTotals } from './comparePlans';
import './plans.css';

const metrics = { cost: 'Total cost', rows: 'Rows', milliseconds: 'Execution time (ms)' } as const;
const changes = { added: 'Added', removed: 'Removed', same: 'Unchanged' } as const;

function NodeMetrics({ node }: { node: PlanNode }) {
  const t = useMessage();
  const { cost, rows, milliseconds } = planTotals({ root: node });
  return <span className="node-metrics">
    {cost != null && <span>{t('Cost')} {cost}</span>}
    {rows != null && <span>{t('Rows')} {rows}</span>}
    {milliseconds != null && <span>{milliseconds} ms</span>}
  </span>;
}

export function PlanComparison({ saved, plan, sql }: { saved: SavedPlan; plan: ExplainPlan; sql: string }) {
  const t = useMessage();
  const before = planTotals(saved.plan);
  const after = planTotals(plan);
  const available = (Object.keys(metrics) as (keyof typeof metrics)[]).filter(key => before[key] != null || after[key] != null);
  const nodes = useMemo(() => comparePlans(saved.plan.root, plan.root), [saved, plan]);
  return <div className="plan-comparison">
    {saved.plan.analyzed !== plan.analyzed && <p className="notice-warning">{t('One plan is estimated and the other is measured.')}</p>}
    {saved.sql !== sql && <div className="plan-statements">
      <div><strong>{t('Saved')}</strong><pre className="plan-sql">{saved.sql}</pre></div>
      <div><strong>{t('Current')}</strong><pre className="plan-sql">{sql}</pre></div>
    </div>}
    {available.length > 0 && <table className="tool-table">
      <thead><tr><th>{t('Metric')}</th><th>{t('Saved')}</th><th>{t('Current')}</th></tr></thead>
      <tbody>{available.map(key => <tr key={key}>
        <th scope="row">{t(metrics[key])}</th><td>{before[key] ?? '—'}</td><td>{after[key] ?? '—'}</td>
      </tr>)}</tbody>
    </table>}
    {!nodes ? <p>{t('These plans are too large to compare node by node.')}</p> :
      <ul className="plan-diff" aria-label={t('Plan nodes')}>
        {nodes.map(({ kind, depth, before, after }, index) => {
          const node = (after ?? before)!;
          return <li key={index} style={{ paddingInlineStart: Math.min(depth, 20) * 12 }}>
            <span className={`diff-state ${kind}`}>{t(changes[kind])}</span>
            <strong>{node.nodeType}</strong> {node.relationName} {node.indexName}
            {before && <NodeMetrics node={before} />}
            {before && after && (before.totalCost != null || after.totalCost != null || before.actualTotalTime != null || after.actualTotalTime != null) && '→'}
            {after && <NodeMetrics node={after} />}
          </li>;
        })}
      </ul>}
  </div>;
}
