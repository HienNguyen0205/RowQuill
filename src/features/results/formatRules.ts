import type { FormatRule } from '../../ipc/contracts';
import { matchColumn } from './columnFilters';
import { alignDecimal, decimalFromText } from './decimal';
import type { Scalar } from './gridModel';

export const formatRuleLimit = 20;
export interface Domain { min?: string; max?: string }
export type StyleToken = { target: FormatRule['target']; tone: 'accent' | 'positive' | 'warning' | 'danger' | `gradient-${number}` };

export function resolveStyle(cell: Scalar, rules: readonly FormatRule[], domain: Domain): StyleToken | null {
  if (typeof cell !== 'string') return null;
  for (const rule of rules) {
    if (rule.kind === 'condition') {
      if (matchColumn(cell, rule.condition)) return { target: rule.target, tone: rule.tone };
      continue;
    }
    const value = decimalFromText(cell);
    const min = domain.min === undefined ? undefined : decimalFromText(domain.min);
    const max = domain.max === undefined ? undefined : decimalFromText(domain.max);
    if (!value || !min || !max) continue;
    const { left: maxValue, right: minValue, scale } = alignDecimal(max, min);
    const span = maxValue - minValue;
    const delta = alignDecimal(value, { units: minValue, scale });
    const scaledSpan = span * 10n ** BigInt(delta.scale - scale);
    const position = delta.left - delta.right;
    const tint = span === 0n ? 2 : position <= 0 ? 0 : position >= scaledSpan ? 4 : Number((position * 4n + scaledSpan / 2n) / scaledSpan);
    return { target: rule.target, tone: `gradient-${tint}` };
  }
  return null;
}
