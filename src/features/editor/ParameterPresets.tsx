import { useEffect, useState } from 'react';
import { useMessage } from '../../app/strings';
import { parameterPresets } from '../../ipc/client';
import { errorMessage, type ParameterPreset, type PresetChange, type PresetScope, type QueryParameterValues } from '../../ipc/contracts';

export function ParameterPresets({ scope, collect, select, disabled }: {
  scope: PresetScope;
  collect: () => QueryParameterValues;
  select: (values: QueryParameterValues) => void;
  disabled: boolean;
}) {
  const t = useMessage();
  const [items, setItems] = useState<ParameterPreset[]>([]);
  const [id, setId] = useState('');
  const [name, setName] = useState('');
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let live = true;
    void parameterPresets(scope).then(next => { if (live) setItems(next); })
      .catch(problem => { if (live) setError(errorMessage(problem)); });
    return () => { live = false; };
  }, [scope]);

  async function change(action: PresetChange) {
    setBusy(true);
    setError('');
    try {
      const next = await parameterPresets(scope, action);
      setItems(next);
      if (action.kind === 'delete') setId('');
      else {
        const saved = next.find(item => item.name === action.name.trim());
        if (saved) setId(saved.id);
      }
      setName('');
    } catch (problem) { setError(errorMessage(problem)); }
    finally { setBusy(false); }
  }

  return <fieldset className="parameter-presets" disabled={busy}>
    <legend>{t('Parameter presets')}</legend>
    <label>{t('Saved preset')}<select value={id} onChange={event => {
      const item = items.find(item => item.id === event.target.value);
      setId(event.target.value);
      setName('');
      setError('');
      if (item) select(item.values);
    }}>
      <option value="">{t('Choose a preset')}</option>
      {items.map(item => <option key={item.id} value={item.id}>{item.name}</option>)}
    </select></label>
    <label>{t('Preset name')}<input value={name} onChange={event => setName(event.target.value)} maxLength={128} /></label>
    <div className="parameter-preset-actions">
      <button type="button" className="quiet-button" disabled={disabled || !name.trim() || items.length >= 20}
        onClick={() => void change({ kind: 'save', name, values: collect(), sensitive: [] })}>{t('Save preset')}</button>
      <button type="button" className="quiet-button" disabled={disabled || !id || !name.trim() || items.length >= 20}
        onClick={() => void change({ kind: 'duplicate', id, name })}>{t('Duplicate preset')}</button>
      <button type="button" className="quiet-button" disabled={!id || !name.trim()}
        onClick={() => void change({ kind: 'rename', id, name })}>{t('Rename preset')}</button>
      <button type="button" className="quiet-button" disabled={!id}
        onClick={() => void change({ kind: 'delete', id })}>{t('Delete preset')}</button>
    </div>
    {error && <p role="alert" className="notice-error">{error}</p>}
  </fieldset>;
}
