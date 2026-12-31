import { Braces } from 'lucide-react';
import { useState } from 'react';
import { useMessage } from '../../app/strings';
import type { QueryParameterValue, QueryParameterValues } from '../../ipc/contracts';
import { TableDialog } from '../table/EditDiff';

type Field = { name: string; kind: QueryParameterValue['kind']; value: string };
const kinds = { auto: 'Auto', text: 'Text', number: 'Number', null: 'NULL' } as const;
const label = (name: string) => name.startsWith('?') ? name : `:${name}`;
const decimal = /^-?(?:0|[1-9][0-9]*)(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?$/;

export function QueryParametersDialog({ names, initial, remember: rememberByDefault, onClose, onApply }: {
  names: string[];
  initial: ReadonlyMap<string, QueryParameterValue>;
  remember: boolean;
  onClose(): void;
  onApply(values: QueryParameterValues, remember: boolean): void;
}) {
  const t = useMessage();
  const [remember, setRemember] = useState(rememberByDefault);
  const [fields, setFields] = useState<Field[]>(() => names.map(name => {
    const previous = initial.get(name);
    return { name, kind: previous?.kind ?? 'auto', value: previous && 'value' in previous ? previous.value : '' };
  }));
  const badNumber = fields.some(({ kind, value }) => kind === 'number' && !decimal.test(value));
  const update = (name: string, change: Partial<Field>) => setFields(rows => rows.map(row => row.name === name ? { ...row, ...change } : row));

  return <TableDialog title="Query parameters" description="Auto uses numbers as entered and treats other values as text." icon={<Braces size={18} />} onClose={onClose}>
    <form onSubmit={event => {
      event.preventDefault();
      if (badNumber) return;
      const values = Object.fromEntries(fields.map(({ name, kind, value }) => [name, kind === 'null' ? { kind } : { kind, value }]));
      onApply(values, remember);
    }}>
      <div className="connection-fields table-dialog-content query-parameter-fields">
        {fields.map(({ name, kind, value }, index) => <div className="query-parameter-row" key={name}>
          <label><code>{label(name)}</code><input value={value} maxLength={16_384} disabled={kind === 'null'}
            data-autofocus={index === 0 && kind !== 'null' ? true : undefined} autoComplete="off" spellCheck={false}
            aria-invalid={kind === 'number' && !decimal.test(value) ? true : undefined}
            onChange={event => update(name, { value: event.target.value })} /></label>
          <label>{t('Type')}<select value={kind} aria-label={t('Type for {name}').replace('{name}', label(name))}
            data-autofocus={index === 0 && kind === 'null' ? true : undefined}
            onChange={event => update(name, { kind: event.target.value as Field['kind'] })}>
            {Object.entries(kinds).map(([key, label]) => <option key={key} value={key}>{t(label)}</option>)}
          </select></label>
        </div>)}
        {badNumber && <p className="notice-error" role="alert">{t('Enter a valid number for each numeric query parameter.')}</p>}
        <label className="check-field"><input type="checkbox" checked={remember} onChange={event => setRemember(event.target.checked)} />{t('Remember values on this device for this connection')}</label>
      </div>
      <footer className="dialog-footer"><div /> <div>
        <button className="quiet-button" type="button" onClick={onClose}>{t('Cancel')}</button>
        <button className="primary-button" type="submit" disabled={badNumber}>{t('Continue')}</button>
      </div></footer>
    </form>
  </TableDialog>;
}
