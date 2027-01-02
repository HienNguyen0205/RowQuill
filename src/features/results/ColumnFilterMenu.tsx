import { Filter, Plus, X } from 'lucide-react';
import { useMemo, useState } from 'react';
import { useMessage } from '../../app/strings';
import type { ColumnRule } from '../../ipc/contracts';
import { TableDialog } from '../table/EditDiff';
import { columnRuleLimit, columnValueLimit, compareColumnValues, type ColumnRuleMap } from './columnFilters';
import './columnFilters.css';

export const ruleLabels = {
  eq: 'Equals', ne: 'Does not equal', isNull: 'Is NULL', isEmpty: 'Is empty',
  contains: 'Contains', startsWith: 'Starts with', lt: 'Less than', lte: 'At most',
  gt: 'Greater than', gte: 'At least', between: 'Between (inclusive)', oneOf: 'Selected values',
};

type Op = Exclude<ColumnRule['op'], 'oneOf'>;

export function RuleCondition({ numeric, onAdd, allowEmpty = true, disabled = false }: {
  numeric: boolean; onAdd: (rule: ColumnRule) => void; allowEmpty?: boolean; disabled?: boolean;
}) {
  const t = useMessage();
  const [op, setOp] = useState<Op>('eq');
  const [value, setValue] = useState('');
  const [upper, setUpper] = useState('');
  const [type, setType] = useState<'text' | 'number'>(numeric ? 'number' : 'text');
  const comparison = ['lt', 'lte', 'gt', 'gte', 'between'].includes(op);
  const kind = numeric ? type : 'text';
  const noValue = op === 'isNull' || op === 'isEmpty';
  const invalid = !noValue && (!value || (comparison && kind === 'number' && compareColumnValues(value, value, kind) === undefined)
    || (op === 'between' && (!upper || (compareColumnValues(value, upper, kind) ?? 1) > 0)));
  function append() {
    if (invalid) return;
    switch (op) {
      case 'isNull': case 'isEmpty': onAdd({ op }); break;
      case 'between': onAdd({ op, lower: value, upper, type: kind }); break;
      case 'lt': case 'lte': case 'gt': case 'gte': onAdd({ op, value, type: kind }); break;
      default: onAdd({ op, value });
    }
    setValue('');
    setUpper('');
  }

  return <div className="column-condition">
    <label>{t('Condition')}<select value={op} onChange={event => setOp(event.target.value as Op)}>
      {(Object.keys(ruleLabels) as ColumnRule['op'][]).filter(id => id !== 'oneOf' && (allowEmpty || id !== 'isNull')).map(id =>
        <option key={id} value={id}>{t(ruleLabels[id])}</option>)}
    </select></label>
    {comparison && numeric && <label>{t('Compare as')}<select value={kind} onChange={event => setType(event.target.value as 'text' | 'number')}>
      <option value="number">{t('Number')}</option><option value="text">{t('Text')}</option>
    </select></label>}
    {!noValue && <label>{t(op === 'between' ? 'Lower value' : 'Value')}<input value={value} maxLength={1024}
      onChange={event => setValue(event.target.value)} /></label>}
    {op === 'between' && <label>{t('Upper value')}<input maxLength={1024} value={upper} onChange={event => setUpper(event.target.value)} /></label>}
    <button type="button" className="quiet-button" disabled={disabled || invalid} onClick={append}><Plus size={14} />{t('Add condition')}</button>
  </div>;
}

export function ruleDescription(rule: ColumnRule, label: string) {
  switch (rule.op) {
    case 'isNull': case 'isEmpty': return label;
    case 'oneOf': return `${label} (${rule.values.length})`;
    case 'between': return `${label}: ${rule.lower} – ${rule.upper}`;
    default: return `${label}: ${rule.value}`;
  }
}

export function ColumnFilterMenu({ label, server, numeric, values, rules, onApply, onClose }: {
  label: string;
  server: boolean;
  numeric: boolean;
  values: Iterable<string>;
  rules: readonly ColumnRule[];
  onApply: (rules: readonly ColumnRule[]) => void;
  onClose: () => void;
}) {
  const t = useMessage();
  const [search, setSearch] = useState('');
  const [selected, setSelected] = useState(() => new Set(rules.flatMap(rule => rule.op === 'oneOf' ? rule.values : [])));
  const [conditions, setConditions] = useState(() => rules.filter(rule => rule.op !== 'oneOf'));
  const [unmatched, setUnmatched] = useState(false);
  const candidates = useMemo(() => [...new Set([...values, ...selected])].sort((a, b) => a.localeCompare(b)), [values, selected]);
  const filtered = candidates.filter(value => value.toLocaleLowerCase().includes(search.toLocaleLowerCase()));
  const atLimit = selected.size >= columnValueLimit;
  const atRuleLimit = conditions.length + Number(selected.size > 0) >= columnRuleLimit;

  return <TableDialog title="Column filter" icon={<Filter size={18} />} description={server ? 'Server filter before paging' : 'Filter loaded rows'} onClose={onClose}>
    <div className="table-dialog-content column-filter-dialog">
      <strong>{label}</strong>
      <label className="grid-filter"><input data-autofocus aria-label={t('Find loaded values')} placeholder={t('Find loaded values')} value={search} onChange={event => setSearch(event.target.value)} /></label>
      {filtered.length > 0 && <div className="column-filter-choices">
        {filtered.slice(0, 150).map(value => <label key={value} title={value}>
          <input type="checkbox" checked={selected.has(value)} disabled={!selected.has(value) && (atLimit || !selected.size && atRuleLimit)}
            onChange={event => {
              const checked = event.target.checked;
              setSelected(current => {
                const next = new Set(current);
                if (checked) next.add(value); else next.delete(value);
                return next;
              });
            }} /> <span>{value === '' ? t('Empty text') : value}</span>
        </label>)}
      </div>}
      {filtered.length > 150 && <p>{t('Search to narrow the loaded values.')}</p>}
      <p role="status">{t('{count} of 100 values selected').replace('{count}', String(selected.size))}</p>
      <button type="button" className="quiet-button" disabled={!selected.size} onClick={() => setSelected(new Set())}>{t('Clear selected values')}</button>
      <RuleCondition numeric={numeric} disabled={atRuleLimit} onAdd={rule => {
        if (rule.op !== 'oneOf') setConditions(current => [...current, rule]);
      }} />
      {conditions.length > 0 && <ul className="column-filter-conditions">{conditions.map((rule, index) => <li key={index}>
        <span>{ruleDescription(rule, t(ruleLabels[rule.op]))}</span>
        <button type="button" className="icon-button" aria-label={t('Remove condition')} onClick={() => setConditions(current => current.filter((_, entry) => entry !== index))}><X size={14} /></button>
      </li>)}</ul>}
      {atRuleLimit && <p>{t('A column can have up to eight conditions.')}</p>}
      {unmatched && <p className="notice-error" role="alert">{t('Choose values or add a condition.')}</p>}
    </div>
    <footer className="dialog-footer">
      <button type="button" className="quiet-button" onClick={() => onApply([])}>{t('Clear column filter')}</button>
      <div><button type="button" className="quiet-button" onClick={onClose}>{t('Cancel')}</button>
        <button type="button" className="primary-button" onClick={() => {
          const filters: ColumnRule[] = [...conditions];
          if (selected.size) filters.push({ op: 'oneOf', values: [...selected] });
          if (filters.length) onApply(filters); else setUnmatched(true);
        }}>{t('Apply column filter')}</button></div>
    </footer>
  </TableDialog>;
}

export function ColumnFilterChips({ columns, rules, scope, disabled, onChange, onOpen }: {
  columns: string[]; rules: ColumnRuleMap; scope: 'page' | 'loaded'; disabled: boolean;
  onChange: (rules: ColumnRuleMap) => void; onOpen: (column: number) => void;
}) {
  const t = useMessage();
  const entries = Object.entries(rules).filter(([, group]) => group.length);
  if (!entries.length) return null;
  return <div className="column-filter-chips" aria-label={t('Active column filters')}>
    <span>{t(scope === 'page' ? 'Filtered on server' : 'Filtered loaded rows')}</span>
    {entries.map(([id, group]) => {
      const name = columns[Number(id)] || t('Column');
      const label = group.map(rule => ruleDescription(rule, t(ruleLabels[rule.op]))).join(' OR ');
      return <span className="column-filter-chip" key={id}>
        <button type="button" className="quiet-button" title={label} disabled={disabled} onClick={() => onOpen(Number(id))}>{name} · {group.length}</button>
        <button type="button" className="icon-button" aria-label={t('Clear filter for {column}').replace('{column}', () => name)}
          disabled={disabled} onClick={() => onChange(Object.fromEntries(entries.filter(([key]) => key !== id)))}><X size={13} /></button>
      </span>;
    })}
    <button type="button" className="quiet-button" disabled={disabled} onClick={() => onChange({})}>{t('Clear column filters')}</button>
  </div>;
}
