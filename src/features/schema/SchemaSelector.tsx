import { useEffect, useState, type ReactNode } from 'react';
import { useMessage } from '../../app/strings';
import { listChildren } from '../../ipc/client';
import { errorMessage, type ConnectionProfile, type ObjectRef } from '../../ipc/contracts';
import { databaseRef } from '../explorer/objectSearch';

export function SchemaSelector({ profiles, initial, label, preferredId, onChange, children, initialFocus, disabled }: {
  profiles: ConnectionProfile[]; initial?: ObjectRef; label: string; preferredId?: string; onChange: (scope?: ObjectRef) => void;
  children?: ReactNode; initialFocus?: boolean; disabled?: boolean;
}) {
  const t = useMessage();
  const [id, setId] = useState(initial?.connectionId ?? preferredId ?? profiles[0]?.id ?? '');
  const [scopes, setScopes] = useState<ObjectRef[]>([]);
  const [name, setName] = useState('');
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState('');
  const current = profiles.find(profile => profile.id === id);
  useEffect(() => {
    if (!current) { onChange(); return; }
    let live = true;
    onChange();
    setScopes([]); setName(''); setLoading(true); setError('');
    void listChildren(databaseRef(current)).then(page => {
      if (!live) return;
      const schemas = page.objects.filter(item => item.kind === 'schema');
      const selected = schemas.find(item => item.connectionId === initial?.connectionId && item.name === initial?.name) ?? schemas[0];
      setScopes(schemas); setName(selected?.name ?? ''); onChange(selected);
    }).catch(issue => { if (live) setError(errorMessage(issue)); })
      .finally(() => { if (live) setLoading(false); });
    return () => { live = false; };
  }, [current, initial, onChange]);
  return <fieldset className="schema-scope" disabled={disabled}>
    <legend>{t(label)}</legend>
    <label>{t('Connection')}<select data-autofocus={initialFocus || undefined} aria-label={`${t(label)} · ${t('Connection')}`} value={id} onChange={event => {
      onChange(); setName(''); setScopes([]); setId(event.target.value);
    }}>
      {!current && <option value="">{t('Select connection')}</option>}
      {profiles.map(profile => <option key={profile.id} value={profile.id}>{profile.label} · {profile.database}</option>)}
    </select></label>
    <label>{t('Schema')}<select aria-label={`${t(label)} · ${t('Schema')}`} disabled={loading || !scopes.length} value={name} onChange={event => {
      setName(event.target.value); onChange(scopes.find(scope => scope.name === event.target.value));
    }}>
      {!scopes.length && <option value="">{t(loading ? 'Loading schemas…' : 'No visible schemas')}</option>}
      {scopes.map(scope => <option value={scope.name} key={scope.name}>{scope.name}</option>)}
    </select></label>
    {children}
    {error && <p role="alert" className="notice-error">{error}</p>}
  </fieldset>;
}
