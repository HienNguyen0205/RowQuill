import { Braces } from 'lucide-react';
import { useState } from 'react';
import { useMessage } from '../../app/strings';
import type { PresetScope, QueryParameterValue, QueryParameterValues } from '../../ipc/contracts';
import { TableDialog } from '../table/EditDiff';
import { ParameterPresets } from './ParameterPresets';

type Field = { name: string; kind: QueryParameterValue['kind']; value: string; entered: boolean; sensitive: boolean };
const kinds = { auto: 'Auto', text: 'Text', number: 'Number', null: 'NULL' } as const;
const label = (name: string) => name.startsWith('?') ? name : `:${name}`;
const decimal = /^-?(?:0|[1-9][0-9]*)(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?$/;

export function generatedKeyKind(name: string): 'number' | 'text' | undefined {
  if (/^rq_key_num_\d+$/.test(name)) return 'number';
  if (/^rq_key_text_\d+$/.test(name)) return 'text';
}

export function QueryParametersDialog({ names, initial, remember: rememberByDefault, scope, onClose, onApply }: {
  names: string[];
  initial: ReadonlyMap<string, QueryParameterValue>;
  remember: boolean;
  scope?: PresetScope;
  onClose(): void;
  onApply(values: QueryParameterValues, remember: boolean): void;
}) {
  const t = useMessage();
  const [remember, setRemember] = useState(rememberByDefault);
  const [fields, setFields] = useState<Field[]>(() => names.map(name => {
    const previous = initial.get(name);
    return { name, kind: generatedKeyKind(name) ?? previous?.kind ?? 'auto', sensitive: false,
      value: previous && 'value' in previous ? previous.value : '', entered: !!previous && 'value' in previous };
  }));
  const badNumber = fields.some(({ kind, value }) => kind === 'number' && !decimal.test(value));
  const missingKey = fields.some(({ name, entered }) => generatedKeyKind(name) && !entered);
  const hasSensitive = fields.some(field => field.sensitive);
  const values = (): QueryParameterValues => Object.fromEntries(fields.map(({ name, kind, value }) => [name, kind === 'null' ? { kind } : { kind, value }]));
  const unsafePresetScope = names.some(name => generatedKeyKind(name) || /password|passwd|secret|token|auth|api_?key|credential/i.test(name)) ||
    /\b(?:password|passwd|identified|secret|api_key|access_token|authorization|credential)\b|:\/\/[^\s]*@/i.test(scope?.sql ?? '');
  const update = (name: string, change: Partial<Field>) => setFields(rows => rows.map(row => row.name === name ? { ...row, ...change } : row));

  return <TableDialog title="Query parameters" description="Auto uses numbers as entered and treats other values as text." icon={<Braces size={18} />} onClose={onClose}>
    <form onSubmit={event => {
      event.preventDefault();
      if (badNumber || missingKey) return;
      onApply(values(), remember && !hasSensitive);
    }}>
      <div className="connection-fields table-dialog-content query-parameter-fields">
        {fields.map(({ name, kind, value, entered, sensitive }, index) => <div className="query-parameter-row" key={name}>
          <label><code>{label(name)}</code><input value={value} maxLength={16_384} disabled={kind === 'null'}
            data-autofocus={index === 0 && kind !== 'null' ? true : undefined} autoComplete="off" spellCheck={false}
            aria-invalid={kind === 'number' && !decimal.test(value) ? true : undefined}
            onChange={event => update(name, { value: event.target.value, entered: true })} />
            {generatedKeyKind(name) === 'text' && !entered && <button type="button" className="quiet-button"
              onClick={() => update(name, { entered: true })}>{t('Use empty text')}</button>}</label>
          <label>{t('Type')}<select value={kind} aria-label={t('Type for {name}').replace('{name}', label(name))}
            disabled={!!generatedKeyKind(name)}
            data-autofocus={index === 0 && kind === 'null' ? true : undefined}
            onChange={event => update(name, { kind: event.target.value as Field['kind'] })}>
            {Object.entries(kinds).map(([key, label]) => <option key={key} value={key}>{t(label)}</option>)}
          </select><span className="parameter-sensitive"><input type="checkbox" checked={sensitive} aria-label={t('Mark {name} as sensitive').replace('{name}', label(name))}
            onChange={event => update(name, { sensitive: event.target.checked })} /> {t('Sensitive')}</span></label>
        </div>)}
        {badNumber && <p className="notice-error" role="alert">{t('Enter a valid number for each numeric query parameter.')}</p>}
        {missingKey && <p role="status">{t('Enter every generated primary key value before continuing.')}</p>}
        <label className="check-field"><input type="checkbox" disabled={hasSensitive} checked={remember && !hasSensitive} onChange={event => setRemember(event.target.checked)} />{t('Remember values on this device for this connection')}</label>
        {scope && !unsafePresetScope && <ParameterPresets scope={scope} collect={values} disabled={badNumber || missingKey || hasSensitive} select={saved =>
          setFields(current => current.map(field => {
            const item = saved[field.name];
            if (!item) return field;
            return { ...field, kind: item.kind, value: 'value' in item ? item.value : '', entered: true };
          }))} />}
      </div>
      <footer className="dialog-footer"><div /> <div>
        <button className="quiet-button" type="button" onClick={onClose}>{t('Cancel')}</button>
        <button className="primary-button" type="submit" disabled={badNumber || missingKey}>{t('Continue')}</button>
      </div></footer>
    </form>
  </TableDialog>;
}
