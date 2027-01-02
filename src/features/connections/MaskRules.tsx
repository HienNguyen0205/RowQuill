import { useMessage } from '../../app/strings';
import type { MaskPolicy, MaskRule } from '../../ipc/contracts';

function tokenColumn(name: string) {
  const key = name.toLowerCase().replace(/[_ -]/g, '');
  return ['token', 'password', 'secret', 'apikey', 'credential', 'bearer'].some(word => key.includes(word));
}

export function MaskRules({ policy, onChange }: { policy: MaskPolicy | null; onChange: (policy: MaskPolicy | null) => void }) {
  const t = useMessage();
  const change = (index: number, fields: Partial<MaskRule>) => {
    if (!policy) return;
    onChange({ ...policy, rules: policy.rules.map((rule, i) => i === index ? { ...rule, ...fields } : rule) });
  };
  const add = (column: string, token = false) => {
    if (!policy || policy.rules.length >= 200) return;
    onChange({ ...policy, rules: [...policy.rules, { column, token, treatment: 'full' }] });
  };
  return <fieldset className="input-stack">
    <legend>{t('Data masking')}</legend>
    <label><input type="checkbox" checked={!!policy} onChange={event => onChange(event.target.checked ? { strict: true, rules: [] } : null)} /> {t('Enable data masking')}</label>
    {policy && <>
      <label><input type="checkbox" checked={policy.strict} onChange={event => onChange({ ...policy, strict: event.target.checked })} /> {t('Mask results whose source is unknown')}</label>
      <small>{t('Rules apply to the selected connection. Use database permissions to control SQL access to the original data.')}</small>
      <small>{t('While masking is on, SQL you run is not added to query history.')}</small>
      {policy.rules.map((rule, index) => {
        const fullOnly = rule.token || tokenColumn(rule.column);
        return <fieldset className="input-stack" key={index}>
        <legend>{t('Masking rule')} {index + 1}</legend>
        <label>{t('Match column by')} <select value={rule.table === undefined ? 'output' : 'source'} onChange={event => change(index, event.target.value === 'source' ? { schema: '', table: '' } : { schema: undefined, table: undefined })}>
          <option value="output">{t('Result column name')}</option><option value="source">{t('Schema and table')}</option>
        </select></label>
        {rule.table !== undefined && <>
          <label>{t('Schema')} <input required value={rule.schema ?? ''} onChange={event => change(index, { schema: event.target.value })} /></label>
          <label>{t('Table')} <input required value={rule.table ?? ''} onChange={event => change(index, { table: event.target.value })} /></label>
        </>}
        <label>{t('Column')} <input required value={rule.column} onChange={event => change(index, { column: event.target.value })} /></label>
        <label><input type="checkbox" checked={!!rule.token} onChange={event => change(index, event.target.checked ? { token: true, treatment: 'full' } : { token: false })} /> {t('Token or credential')}</label>
        <label>{t('Masking style')} <select disabled={fullOnly} value={fullOnly ? 'full' : rule.treatment} onChange={event => change(index, { treatment: event.target.value === 'suffix' ? 'suffix' : 'full' })}>
          <option value="full">{t('Hide the whole value')}</option><option value="suffix">{t('Show up to the last 4 characters')}</option>
        </select></label>
        <small>{t('Example')} <code>{rule.treatment === 'suffix' && !fullOnly ? '•••• 1234' : '••••'}</code></small>
        <button type="button" className="quiet-button" onClick={() => onChange({ ...policy, rules: policy.rules.filter((_, i) => i !== index) })}>{t('Remove masking rule')}</button>
      </fieldset>; })}
      <div className="json-controls">
        <button type="button" className="quiet-button" disabled={policy.rules.length >= 200} onClick={() => add('')}>{t('Add rule')}</button>
        <button type="button" className="quiet-button" disabled={policy.rules.length >= 200} onClick={() => add('email')}>{t('Email')}</button>
        <button type="button" className="quiet-button" disabled={policy.rules.length >= 200} onClick={() => add('phone')}>{t('Phone')}</button>
        <button type="button" className="quiet-button" disabled={policy.rules.length >= 200} onClick={() => add('token', true)}>{t('Token')}</button>
      </div>
    </>}
  </fieldset>;
}
