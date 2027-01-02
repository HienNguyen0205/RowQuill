import { ShieldCheck } from 'lucide-react';
import { useEffect, useMemo, useState } from 'react';
import { useMessage } from '../../app/strings';
import { errorMessage, type ConnectionProfile } from '../../ipc/contracts';
import { listRoles, previewGrant, type GrantEdit, type Principal, type Privilege, type RoleView } from '../../ipc/management';
import { engineOf } from '../connections/connections';
import { TableDialog } from '../table/EditDiff';

const key = ({ name, host }: Principal) => JSON.stringify([name, host]);
const display = ({ name, host }: Principal) => host === null ? name : `${name}@${host}`;
const privileges: Privilege[] = ['select', 'insert', 'update', 'delete', 'references'];
const actions = {
  grant: 'Grant table permission', revoke: 'Revoke table permission', addMember: 'Grant role membership',
  removeMember: 'Revoke role membership', create: 'Create a role or account', drop: 'Drop a role or account',
} as const;

export function Roles({ profiles, activeId, onClose, onDraft }: {
  profiles: ConnectionProfile[]; activeId?: string; onClose: () => void;
  onDraft: (connectionId: string, sql: string) => void;
}) {
  const t = useMessage();
  const [id, setId] = useState(activeId ?? profiles[0]?.id ?? '');
  const [view, setView] = useState<RoleView>();
  const [revision, reload] = useState(0);
  const [principalKey, setPrincipal] = useState('');
  const [roleKey, setRole] = useState('');
  const [action, setAction] = useState<keyof typeof actions>('grant');
  const [schema, setSchema] = useState('');
  const [table, setTable] = useState('');
  const [privilege, setPrivilege] = useState<Privilege>('select');
  const [name, setName] = useState('');
  const [host, setHost] = useState('localhost');
  const [account, setAccount] = useState(false);
  const [confirmation, setConfirmation] = useState('');
  const [draft, setDraft] = useState('');
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState('');
  const profile = profiles.find(item => item.id === id);
  const engine = profile ? engineOf(profile) : 'sqlite';
  const principal = view?.principals.find(entry => key(entry) === principalKey);
  const role = view?.principals.find(entry => key(entry) === roleKey);
  const isSelf = view && principal && key(view.current) === key(principal);
  const confirm = action === 'drop' || action === 'addMember' || isSelf && (action === 'revoke' || action === 'removeMember');
  const parents = useMemo(() => {
    const edges = new Map<string, Principal[]>();
    for (const { member, role } of view?.memberships ?? []) {
      const id = key(member);
      const group = edges.get(id);
      if (group) group.push(role); else edges.set(id, [role]);
    }
    const result: Principal[] = [];
    const seen = new Set([principalKey]);
    const queue = [principalKey];
    while (queue.length) {
      for (const role of edges.get(queue.pop()!) ?? []) {
        const id = key(role);
        if (seen.has(id)) continue;
        seen.add(id); queue.push(id); result.push(role);
      }
    }
    return result;
  }, [view, principalKey]);
  const direct = view?.grants.filter(entry => key(entry.principal) === principalKey) ?? [];
  const inherited = view?.grants.filter(entry => parents.some(parent => key(parent) === key(entry.principal))) ?? [];

  // The direct permissions that the draft changes, before and after it runs.
  const before = action === 'grant' || action === 'revoke'
    ? direct.filter(entry => entry.schema === schema && entry.table === table).map(entry => entry.privilege.toUpperCase())
    : (view?.memberships ?? []).filter(edge => key(edge.member) === principalKey).map(edge => display(edge.role));
  const item = action === 'grant' || action === 'revoke' ? privilege.toUpperCase() : role ? display(role) : '';
  const rest = before.filter(entry => entry !== item);
  const after = action === 'grant' || action === 'addMember' ? [...rest, item] : rest;

  useEffect(() => {
    setDraft(''); setView(undefined); setConfirmation(''); setProblem('');
    if (engine === 'sqlite' || !id) { setBusy(false); return; }
    let live = true;
    setBusy(true);
    void listRoles(id).then(value => {
      if (!live) return;
      setView(value);
      setPrincipal(value.principals[0] ? key(value.principals[0]) : '');
    }).catch(error => { if (live) setProblem(errorMessage(error)); })
      .finally(() => { if (live) setBusy(false); });
    return () => { live = false; };
  }, [id, engine, revision]);

  function edit(): GrantEdit | undefined {
    if (action === 'create') return name && (engine !== 'mysql' || host) ? { kind: 'create', principal: { name, host: engine === 'mysql' ? host : null }, account } : undefined;
    if (!principal || confirm && confirmation !== display(principal)) return undefined;
    if (action === 'drop') return { kind: 'drop', principal, account };
    if (action === 'addMember' || action === 'removeMember') return role
      ? { kind: 'membership', principal, role, revoke: action === 'removeMember' } : undefined;
    return schema && table ? { kind: 'table', principal, schema, table, privilege, revoke: action === 'revoke' } : undefined;
  }

  async function preview(open = false) {
    const change = edit();
    if (!view || !change) return;
    setBusy(true); setProblem('');
    try {
      const sql = await previewGrant(id, view.stamp, change, confirmation);
      if (open && sql === draft) onDraft(id, sql);
      else setDraft(sql);
    } catch (error) { setDraft(''); setProblem(errorMessage(error)); }
    finally { setBusy(false); }
  }

  return <TableDialog title="Users and roles" className="management-dialog" icon={<ShieldCheck size={18} />} busy={busy} onClose={onClose}>
    <div className="table-dialog-content management-content" onChange={() => setDraft('')}>
      <fieldset className="connection-fields" disabled={busy}>
        <label>{t('Connection')}<select data-autofocus value={id} onChange={event => setId(event.target.value)}>
          {profiles.map(item => <option key={item.id} value={item.id}>{item.label}</option>)}
        </select></label>
        {view && <label>{t('Account or role')}<select value={principalKey} onChange={event => { setPrincipal(event.target.value); setConfirmation(''); }}>
          {view.principals.map(item => <option key={key(item)} value={key(item)}>{display(item)}</option>)}
        </select></label>}
      </fieldset>
      {engine === 'sqlite' && <p>{t('SQLite uses file permissions instead of database users and roles.')}</p>}
      {view && <>
        {view.partial && <p>{t('Only permissions visible to this account are shown.')}</p>}
        {principal && <div className="management-result">
          <h3>{display(principal)}</h3>
          <p>{t('Visible role memberships')} · {parents.map(display).join(', ') || '—'}</p>
          <ul>{[...direct.map(entry => ({ ...entry, direct: true })), ...inherited.map(entry => ({ ...entry, direct: false }))].slice(0, 200).map((entry, index) =>
            <li key={index}><code>{entry.privilege} · {entry.schema}.{entry.table}</code> · {entry.direct ? t('Direct grant') : display(entry.principal)}</li>)}</ul>
        </div>}
        <fieldset className="connection-fields" disabled={busy}>
          <label>{t('Operation')}<select value={action} onChange={event => { setAction(event.target.value as keyof typeof actions); setConfirmation(''); }}>
            {Object.entries(actions).map(([value, label]) => <option key={value} value={value}>{t(label)}</option>)}
          </select></label>
          {action === 'create' && <>
            <label>{t('New role or account name')}<input value={name} onChange={event => setName(event.target.value)} /></label>
            {engine === 'mysql' && <label>{t('Account host')}<input value={host} onChange={event => setHost(event.target.value)} /></label>}
          </>}
          {engine === 'mysql' && (action === 'create' || action === 'drop') && <label className="check-field"><input type="checkbox" checked={account}
            onChange={event => setAccount(event.target.checked)} />{t('MySQL user account')}</label>}
          {(action === 'grant' || action === 'revoke') && <>
            <label>{t('Schema')}<input value={schema} onChange={event => setSchema(event.target.value)} /></label>
            <label>{t('Table')}<input value={table} onChange={event => setTable(event.target.value)} /></label>
            <label>{t('Permission')}<select value={privilege} onChange={event => setPrivilege(event.target.value as Privilege)}>
              {privileges.map(item => <option key={item} value={item}>{item.toUpperCase()}</option>)}
            </select></label>
          </>}
          {(action === 'addMember' || action === 'removeMember') && <label>{t('Membership role')}<select value={roleKey} onChange={event => setRole(event.target.value)}>
            <option value="">{t('Choose a role')}</option>
            {view.principals.filter(item => key(item) !== principalKey).map(item => <option key={key(item)} value={key(item)}>{display(item)}</option>)}
          </select></label>}
          {confirm && <label>{t('Type the exact account or role name')}<input value={confirmation} onChange={event => setConfirmation(event.target.value)} /></label>}
        </fieldset>
        {draft && action !== 'create' && action !== 'drop' && <p>{t('Before')} · <code>{before.join(', ') || '—'}</code> → {t('After')} · <code>{after.join(', ') || '—'}</code></p>}
        {draft && <pre className="management-sql" aria-label={t('Permission SQL draft')}>{draft}</pre>}
      </>}
      {problem && <p role="alert" className="notice-error">{t(problem)}</p>}
    </div>
    <footer className="dialog-footer"><div>
      <button type="button" className="quiet-button" disabled={busy || engine === 'sqlite'} onClick={() => reload(revision + 1)}>{t('Reload permissions')}</button>
    </div><div>
      <button type="button" className="quiet-button" disabled={busy} onClick={onClose}>{t('Close')}</button>
      {draft ? <button type="button" className="primary-button" disabled={busy} onClick={() => void preview(true)}>{t('Open as SQL draft')}</button>
        : <button type="button" className="primary-button" disabled={busy || !edit()} onClick={() => void preview()}>{t('Preview permission change')}</button>}
    </div></footer>
  </TableDialog>;
}
