import { ArrowDown, ArrowUp, Paintbrush, X } from 'lucide-react';
import { useState } from 'react';
import { useMessage } from '../../app/strings';
import { errorMessage, type FormatRule, type ViewRules } from '../../ipc/contracts';
import { TableDialog } from '../table/EditDiff';
import { numericColumn } from './columnFilters';
import { RuleCondition, ruleDescription, ruleLabels } from './ColumnFilterMenu';
import { formatRuleLimit, resolveStyle, type Domain } from './formatRules';
import type { VisibleSlice } from './gridModel';
import { summarize } from './statistics';

const tones = { accent: 'Accent', positive: 'Positive', warning: 'Warning', danger: 'Danger' } as const;

export function FormatRulesPanel({ slice, maskedColumns, value, onSave, onClose, domain }: {
  slice: VisibleSlice; maskedColumns: ReadonlySet<number>; value: ViewRules; domain: ReadonlyMap<number, Domain>;
  onSave: (configuration: ViewRules) => Promise<void>; onClose: () => void;
}) {
  const t = useMessage();
  const [draft, setDraft] = useState(value);
  const [column, setColumn] = useState(slice.columnIds.find(id => !maskedColumns.has(id)) ?? -1);
  const [target, setTarget] = useState<FormatRule['target']>('background');
  const [tone, setTone] = useState<keyof typeof tones>('accent');
  const [kind, setKind] = useState<FormatRule['kind']>('condition');
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState('');
  const eligible = slice.columns.filter(item => !maskedColumns.has(item.id));
  const dataType = slice.columns[column]?.typeHint;
  const limit = draft.rules.length >= formatRuleLimit;
  const invalidColumn = !eligible.some(item => item.id === column);
  const exampleRow = slice.rowIds.find(row => typeof slice.cell(row, column) === 'string');
  const sample = exampleRow === undefined ? null : slice.cell(exampleRow, column);
  const matching = draft.rules.filter(rule => rule.column === column);
  const previewDomain = domain.get(column) ?? (matching.some(rule => rule.kind === 'gradient')
    ? summarize(slice.rowIds.map(row => slice.cell(row, column))) : {});
  const style = draft.enabled ? resolveStyle(sample, matching, previewDomain) : null;

  function add(rule: FormatRule) {
    if (!limit && !invalidColumn) setDraft(current => ({ ...current, rules: [...current.rules, rule] }));
  }

  function move(index: number, to: number) {
    const rules = [...draft.rules];
    [rules[index], rules[to]] = [rules[to], rules[index]];
    setDraft({ ...draft, rules });
  }

  async function save() {
    setBusy(true);
    try { await onSave(draft); onClose(); }
    catch (error) { setProblem(errorMessage(error)); }
    finally { setBusy(false); }
  }

  return <TableDialog title="Conditional formatting" icon={<Paintbrush size={18} />} busy={busy} onClose={onClose}>
    <div className="table-dialog-content formatting-rules">
      <label className="check-field"><input type="checkbox" checked={draft.enabled}
        onChange={event => setDraft({ ...draft, enabled: event.target.checked })} />{t('Enable formatting rules')}</label>
      <ol className="column-filter-conditions">{draft.rules.map((rule, index) => <li key={rule.id}>
        <span>{slice.columns[rule.column]?.label || t('Column')} · {rule.kind === 'gradient' ? t('Gradient') : ruleDescription(rule.condition, t(ruleLabels[rule.condition.op]))}</span>
        <button className="icon-button" type="button" aria-label={t('Move formatting rule up')} disabled={index === 0} onClick={() => move(index, index - 1)}><ArrowUp size={14} /></button>
        <button className="icon-button" type="button" aria-label={t('Move formatting rule down')} disabled={index + 1 === draft.rules.length} onClick={() => move(index, index + 1)}><ArrowDown size={14} /></button>
        <button className="icon-button" type="button" aria-label={t('Remove formatting rule')} onClick={() => setDraft({ ...draft, rules: draft.rules.filter(item => item.id !== rule.id) })}><X size={14} /></button>
      </li>)}</ol>
      <div className="column-condition">
        <label>{t('Formatting column')}<select data-autofocus value={column} onChange={event => setColumn(Number(event.target.value))}>
          {eligible.map(item => <option value={item.id} key={item.id}>{item.label || t('Column')}</option>)}
        </select></label>
        <label>{t('Style type')}<select value={kind} onChange={event => setKind(event.target.value as FormatRule['kind'])}>
          <option value="condition">{t('Condition')}</option><option value="gradient">{t('Gradient')}</option>
        </select></label>
        <label>{t('Apply color to')}<select value={target} onChange={event => setTarget(event.target.value as FormatRule['target'])}>
          <option value="background">{t('Background')}</option><option value="text">{t('Text')}</option>
        </select></label>
        {kind === 'condition' && <label>{t('Color')}<select value={tone} onChange={event => setTone(event.target.value as keyof typeof tones)}>
          {Object.entries(tones).map(([key, name]) => <option value={key} key={key}>{t(name)}</option>)}
        </select></label>}
      </div>
      {kind === 'gradient' ? <button type="button" className="quiet-button" disabled={limit || invalidColumn || !numericColumn(dataType)}
        onClick={() => add({ id: crypto.randomUUID(), column, target, kind: 'gradient' })}>{t('Add gradient')}</button>
        : <RuleCondition key={column} allowEmpty={false} numeric={numericColumn(dataType)} disabled={limit || invalidColumn}
          onAdd={condition => add({ id: crypto.randomUUID(), column, target, kind: 'condition', tone, condition })} />}
      {limit && <p role="status">{t('A view can have up to 20 formatting rules.')}</p>}
      <p>{t('Preview')} <span className="format-example" data-format-tone={style?.tone} data-format-target={style?.target}>
        {typeof sample === 'string' ? sample.slice(0, 100) : t('No sample available')}
      </span></p>
      {problem && <p role="alert" className="notice-error">{problem}</p>}
    </div>
    <footer className="dialog-footer"><div /><div>
      <button type="button" className="quiet-button" disabled={busy} onClick={onClose}>{t('Cancel')}</button>
      <button type="button" className="primary-button" disabled={busy} onClick={() => void save()}>{t('Save formatting rules')}</button>
    </div></footer>
  </TableDialog>;
}
