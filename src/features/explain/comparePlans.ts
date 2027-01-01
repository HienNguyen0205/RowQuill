import type { ExplainPlan, PlanNode } from '../../ipc/contracts';

export interface PlanRow { kind: 'same' | 'added' | 'removed'; depth: number; before?: PlanNode; after?: PlanNode }
export interface PlanTotals { cost?: number; rows?: number; milliseconds?: number }

export function planTotals(plan: Pick<ExplainPlan, 'root' | 'executionTime'>): PlanTotals {
  const { totalCost, actualRows, planRows, actualTotalTime } = plan.root;
  const rows = actualRows ?? planRows;
  const milliseconds = plan.executionTime ?? actualTotalTime;
  const totals: PlanTotals = {};
  if (totalCost != null) totals.cost = totalCost;
  if (rows != null) totals.rows = rows;
  if (milliseconds != null) totals.milliseconds = milliseconds;
  return totals;
}

function preorder(root: PlanNode) {
  const entries: { node: PlanNode; depth: number; key: string }[] = [];
  function visit(node: PlanNode, depth: number): boolean {
    // shortcut: cap each tree at 1,000 nodes to bound the quadratic LCS table, use a linear-space diff for larger plans.
    if (entries.length === 1000) return false;
    entries.push({ node, depth, key: JSON.stringify([node.nodeType, node.relationName, node.indexName]) });
    for (const child of node.children) {
      if (!visit(child, depth + 1)) return false;
    }
    return true;
  }
  return visit(root, 0) ? entries : undefined;
}

export function comparePlans(before: PlanNode, after: PlanNode): PlanRow[] | undefined {
  const left = preorder(before);
  const right = preorder(after);
  if (!left || !right) return undefined;

  // Longest common subsequence of the two suffixes starting at i and j.
  const lengths = Array.from({ length: left.length + 1 }, () => new Uint16Array(right.length + 1));
  for (let i = left.length - 1; i >= 0; i--) {
    for (let j = right.length - 1; j >= 0; j--) {
      lengths[i][j] = left[i].key === right[j].key
        ? 1 + lengths[i + 1][j + 1]
        : Math.max(lengths[i + 1][j], lengths[i][j + 1]);
    }
  }

  const rows: PlanRow[] = [];
  let i = 0, j = 0;
  while (i < left.length || j < right.length) {
    const a = left[i], b = right[j];
    if (a && b && a.key === b.key) {
      rows.push({ kind: 'same', depth: b.depth, before: a.node, after: b.node });
      i++;
      j++;
    } else if (!b || (a && lengths[i + 1][j] >= lengths[i][j + 1])) {
      rows.push({ kind: 'removed', depth: a.depth, before: a.node });
      i++;
    } else {
      rows.push({ kind: 'added', depth: b.depth, after: b.node });
      j++;
    }
  }
  return rows;
}
