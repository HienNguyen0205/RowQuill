import { CheckCircle2, Database, FolderOpen, LoaderCircle, ShieldCheck, X } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import { errorMessage, type ConnectionProfile, type ConnectionTest, type CredentialChange, type CredentialStorage, type Engine, type Environment } from '../../ipc/contracts';
import { connectionCopy, engineNames, engineOf, environmentLabels, newConnection, sameEntraTarget, sameSshCredentialScope } from './connections';
import { SshSettings } from './SshSettings';
import { EntraSignIn, useEntraSignIn } from './EntraSignIn';
import { useMessage } from '../../app/strings';

interface Props {
  profile: ConnectionProfile | null;
  initialEngine?: Engine;
  credentialStorage?: CredentialStorage;
  onClose: () => void;
  onSave: (profile: ConnectionProfile, credential: CredentialChange, sshCredential?: CredentialChange, entraReceipt?: string, targetConfirmation?: string) => Promise<unknown>;
  onSafety?: (connectionId: string) => void;
  onTest: (profile: ConnectionProfile, password?: string, sshPassword?: string) => Promise<ConnectionTest>;
  onOpenCa: () => Promise<string | null>;
  onChooseSsh?: (privateKey: boolean) => Promise<string | null>;
  onChooseSqlite?: () => Promise<string | null>;
  onForgetEntra?: (connectionId: string) => Promise<void>;
  onRemove?: (connectionId: string) => Promise<void>;
}

const guid = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i;

export const removeConfirmation = 'Remove this connection and its saved credentials? Query history and audit events are kept.';

export function ConnectionDialog({ profile, initialEngine, credentialStorage = 'windows', onClose, onSave, onSafety, onTest, onOpenCa, onChooseSsh, onChooseSqlite, onForgetEntra, onRemove }: Props) {
  const t = useMessage();
  const copy = Object.fromEntries(Object.entries(connectionCopy).map(([key, text]) => [key, t(text)])) as Record<keyof typeof connectionCopy, string>;
  const [draft, setDraft] = useState(() => profile ? { ...profile } : newConnection(initialEngine));
  const engine = engineOf(draft);
  const localFile = engine === 'sqlite';
  const entra = engine === 'postgres' && draft.entra;
  const login = useEntraSignIn();
  const canRemember = credentialStorage !== 'session';
  const credentialHint = t(credentialStorage === 'keychain' ? 'Stored in macOS Keychain.' : credentialStorage === 'windows' ? 'Stored in Windows Credential Manager.' : 'Passwords are held for this app session.');
  const [password, setPassword] = useState('');
  const [remember, setRemember] = useState(false);
  const [forget, setForget] = useState(false);
  const [sshPassword, setSshPassword] = useState('');
  const [rememberSsh, setRememberSsh] = useState(false);
  const [forgetSsh, setForgetSsh] = useState(false);
  const [rememberEntra, setRememberEntra] = useState(false);
  const [pending, setPending] = useState<'test' | 'save' | 'forget' | 'remove' | null>(null);
  const [error, setError] = useState('');
  const [result, setResult] = useState<ConnectionTest | null>(null);
  const [targetConfirmation, setTargetConfirmation] = useState('');
  const environmentChange = profile?.environment !== draft.environment &&
    (profile?.environment === 'production' || draft.environment === 'production');
  const requestedName = profile?.label ?? draft.label.trim();
  const dialog = useRef<HTMLDialogElement>(null);
  const save = useRef<HTMLButtonElement>(null);
  const remove = useRef<HTMLButtonElement>(null);
  const working = !!pending || !!login.flow;
  const needsSignIn = !!entra && !sameEntraTarget(profile, draft) && !login.verified;
  const connected = login.verified?.result.connection ?? result;

  useEffect(() => {
    const active = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const element = dialog.current;
    if (element && typeof element.showModal === 'function') element.showModal();
    else element?.setAttribute('open', '');
    element?.querySelector('input')?.focus();
    return () => { element?.close?.(); active?.focus(); };
  }, []);
  useEffect(() => { if (login.verified) save.current?.focus(); }, [login.verified]);

  function update<K extends keyof ConnectionProfile>(key: K, value: ConnectionProfile[K]) {
    if (draft.entra && (key === 'host' || key === 'database' || key === 'user' || key === 'entra')) login.discard();
    setDraft(current => ({ ...current, [key]: value }));
    setError('');
    setResult(null);
  }

  function updateSsh(value: ConnectionProfile['ssh']) {
    if (!sameSshCredentialScope(draft.ssh, value)) { setSshPassword(''); setRememberSsh(false); setForgetSsh(false); }
    update('ssh', value);
  }

  function chooseEngine(next: Engine) {
    login.discard();
    const defaults = newConnection(next);
    setDraft({ ...defaults, id: draft.id, label: draft.label === `Local ${engineNames[engine]}` ? defaults.label : draft.label,
      group: draft.group, environment: draft.environment, saveHistory: draft.saveHistory });
    setPassword(''); setRemember(false); setForget(false);
    setSshPassword(''); setRememberSsh(false); setForgetSsh(false);
    setError(''); setResult(null);
  }

  function chooseAuthentication(method: string) {
    login.discard();
    setPassword(''); setRemember(false); setForget(false);
    setSshPassword(''); setRememberSsh(false); setForgetSsh(false);
    setError(''); setResult(null);
    setDraft(current => method === 'entra'
      ? { ...current, entra: profile?.entra ?? { tenantId: '', clientId: '' }, tls: { mode: 'verifyFull' }, port: 5432, ssh: null,
          user: !profile && current.user === 'postgres' ? '' : current.user }
      : { ...current, entra: undefined });
  }

  async function chooseSqlite() {
    try { const path = await onChooseSqlite?.(); if (path) update('sqlitePath', path); }
    catch (issue) { setError(errorMessage(issue)); }
  }

  function validatedDraft() {
    const sqlitePath = draft.sqlitePath?.trim();
    const cleaned = { ...draft, sqlitePath, label: draft.label.trim(), host: draft.host.trim(), group: draft.group?.trim() || null,
      ssh: draft.ssh ? { ...draft.ssh, host: draft.ssh.host.trim(), user: draft.ssh.user.trim() } : null };
    if (localFile) cleaned.database = sqlitePath?.split(/[\\/]/).pop() ?? '';
    if (!cleaned.label || (localFile ? !cleaned.database : !cleaned.host || !cleaned.database.trim() || !cleaned.user.trim() ||
        !Number.isInteger(cleaned.port) || cleaned.port < 1 || cleaned.port > 65535)) {
      setError(localFile ? t('Enter a name and choose an existing SQLite database file.') : copy.profileError);
      return;
    }
    const limit = cleaned.queryTimeoutSeconds ?? 120;
    if (!Number.isInteger(limit) || limit < 10 || limit > 86400) {
      setError(t('Enter a query timeout between 10 and 86,400 seconds.'));
      return;
    }
    if (cleaned.entra) {
      const ids = { tenantId: cleaned.entra.tenantId.trim(), clientId: cleaned.entra.clientId.trim() };
      if (!guid.test(ids.tenantId) || !guid.test(ids.clientId)) {
        setError(t('Enter the Microsoft Entra tenant and application IDs.'));
        return;
      }
      if (!/^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.postgres\.database\.azure\.com$/i.test(cleaned.host)) {
        setError(t('Enter the Azure PostgreSQL server hostname.'));
        return;
      }
      cleaned.entra = ids;
    }
    return cleaned;
  }

  function startEntra() {
    const cleaned = validatedDraft();
    if (!cleaned?.entra) return;
    setError(''); setResult(null);
    void login.start(cleaned, canRemember && rememberEntra);
  }

  async function forgetCurrentEntra() {
    if (!profile?.entra || !onForgetEntra) return;
    login.discard();
    setPending('forget'); setResult(null); setError('');
    try {
      await onForgetEntra(profile.id);
      login.setStatus('Saved Microsoft Entra sign-in cleared.');
    } catch (issue) { setError(errorMessage(issue)); }
    finally { setPending(null); }
  }

  async function removeCurrent() {
    if (!profile || !onRemove || !window.confirm(t(removeConfirmation))) return;
    login.discard();
    setPending('remove'); setError('');
    try { await onRemove(profile.id); }
    catch (issue) { setError(errorMessage(issue)); }
    finally { setPending(null); window.requestAnimationFrame(() => remove.current?.focus()); }
  }

  async function submit(kind: 'test' | 'save') {
    if (working || (kind === 'save' && needsSignIn)) return;
    const cleaned = validatedDraft();
    if (!cleaned) return;
    if (kind === 'save' && environmentChange && targetConfirmation !== requestedName) return;
    setPending(kind);
    setError('');
    setResult(null);
    try {
      const credentialChanged = !sameSshCredentialScope(profile?.ssh, cleaned.ssh);
      if (kind === 'test') setResult(await onTest(cleaned, cleaned.entra ? undefined : password || (forget ? '' : undefined), sshPassword || (forgetSsh || credentialChanged ? '' : undefined)));
      else {
        const credential: CredentialChange = password ? { kind: 'set', password, remember: canRemember && remember } : { kind: forget ? 'forget' : 'keep' };
        const sshCredential: CredentialChange = cleaned.ssh && sshPassword ? { kind: 'set', password: sshPassword, remember: canRemember && rememberSsh } : { kind: forgetSsh || credentialChanged ? 'forget' : 'keep' };
        const receipt = cleaned.entra ? login.verified?.id : undefined;
        if (environmentChange) await onSave(cleaned, credential, sshCredential, receipt, targetConfirmation);
        else await onSave(cleaned, credential, sshCredential, receipt);
      }
    } catch (issue) { setError(errorMessage(issue)); }
    finally { setPending(null); }
  }

  async function chooseSsh(privateKey: boolean) {
    try {
      const path = await onChooseSsh?.(privateKey);
      if (path && draft.ssh) updateSsh(privateKey ? { ...draft.ssh, auth: { method: 'privateKey', path } } : { ...draft.ssh, knownHosts: path });
    } catch (issue) { setError(errorMessage(issue)); }
  }

  async function chooseCa() {
    try { const caPem = await onOpenCa(); if (caPem) update('tls', { mode: 'verifyFull', caPem }); }
    catch (issue) { setError(errorMessage(issue)); }
  }

  const title = profile ? copy.edit : copy.new;
  return <dialog ref={dialog} className="connection-dialog" aria-labelledby="connection-title" onCancel={event => { event.preventDefault(); if (login.flow) login.cancel(); else if (!pending) onClose(); }}>
    <header className="dialog-header"><span className="section-icon"><Database size={20} /></span><div><h2 id="connection-title">{title}</h2><p>{t(copy.description)}</p></div><button className="icon-button" aria-label={t(copy.close)} disabled={working} onClick={onClose}><X size={17} /></button></header>
    <form onSubmit={event => { event.preventDefault(); void submit('save'); }} noValidate>
      <fieldset disabled={working} className="connection-fields">
        <label className="wide-field">{t('Database engine')}<select value={engine} disabled={!!profile} onChange={event => chooseEngine(event.target.value as Engine)}>{Object.entries(engineNames).map(([value, label]) => <option key={value} value={value}>{label}</option>)}</select></label>
        <label>{copy.name}<input value={draft.label} onChange={event => update('label', event.target.value)} /></label>
        <label>{copy.group}<input value={draft.group ?? ''} onChange={event => update('group', event.target.value)} placeholder={t('Optional')} /></label>
        {localFile ? <>
          <div className="wide-field database-file-field"><label>{t('SQLite database file')}<input value={draft.sqlitePath ?? ''} onChange={event => update('sqlitePath', event.target.value)} /></label>
            {onChooseSqlite && <button type="button" className="quiet-button" onClick={() => void chooseSqlite()}><FolderOpen size={16} /> {t('Choose SQLite file')}</button>}</div>
          <label className="check-field wide-field"><input type="checkbox" checked={draft.sqliteReadOnly ?? false} onChange={event => update('sqliteReadOnly', event.target.checked)} /> {t('Open database file read-only')}</label>
        </> : <>
        <label>{copy.host}<input value={draft.host} onChange={event => update('host', event.target.value)} /></label>
        <label>{copy.port}<input value={draft.port || ''} type="number" min={1} max={65535} readOnly={!!entra} onChange={event => update('port', Number(event.target.value))} /></label>
        <label>{copy.database}<input value={draft.database} onChange={event => update('database', event.target.value)} /></label>
        <label>{copy.user}<input value={draft.user} placeholder={entra ? t('PostgreSQL role mapped to your Entra identity') : undefined} onChange={event => update('user', event.target.value)} /></label>
        {engine === 'postgres' && <label className="wide-field">{t('Authentication method')}<select value={entra ? 'entra' : 'password'} onChange={event => chooseAuthentication(event.target.value)}>
          <option value="password">{copy.password}</option><option value="entra">{t('Microsoft Entra ID · Azure PostgreSQL')}</option>
        </select></label>}
        {entra ? <>
          <label>{t('Tenant ID')}<input value={entra.tenantId} onChange={event => update('entra', { ...entra, tenantId: event.target.value })} /></label>
          <label>{t('Application ID')}<input value={entra.clientId} onChange={event => update('entra', { ...entra, clientId: event.target.value })} /></label>
          <small className="wide-field tls-note"><ShieldCheck size={15} />{t('Direct Azure connection with TLS certificate and hostname verification.')}</small>
        </> : <>
        <label className="wide-field">{copy.password}<input type="password" value={password} autoComplete="new-password" placeholder={profile ? copy.keepPassword : undefined} onChange={event => { setPassword(event.target.value); setForget(false); setResult(null); }} /></label>
        {(canRemember || (!!profile && !password)) ? <label className="check-field wide-field"><input type="checkbox" checked={password ? remember : forget} onChange={event => password ? setRemember(event.target.checked) : setForget(event.target.checked)} disabled={!password && !profile} /> {profile && !password ? copy.forget : copy.remember}<small>{credentialHint}</small></label> :
          <small className="wide-field">{credentialHint}</small>}
        <label>{copy.tls}<select value={draft.tls.mode} onChange={event => update('tls', event.target.value === 'disabled' ? { mode: 'disabled' } : { mode: 'verifyFull' })}><option value="verifyFull">{copy.verify}</option><option value="disabled">{copy.disable}</option></select></label>
        <div className="wide-field tls-note">
          {draft.tls.mode === 'verifyFull' ? <><ShieldCheck size={15} /><button type="button" className="quiet-button" onClick={() => void chooseCa()}>{copy.caFile}</button>{draft.tls.caPem && <button type="button" className="quiet-button" onClick={() => update('tls', { mode: 'verifyFull' })}>{copy.removeCa}</button>}</> : <span className="notice-warning">{copy.insecure}</span>}
        </div>
        {engine === 'postgres' && onChooseSsh && <SshSettings config={draft.ssh} onChange={updateSsh} password={sshPassword} onPassword={value => { setSshPassword(value); setForgetSsh(false); setResult(null); }} canRemember={canRemember} remember={rememberSsh} onRemember={setRememberSsh} forget={forgetSsh} onForget={setForgetSsh} saved={!!profile?.ssh && sameSshCredentialScope(profile.ssh, draft.ssh)} onChoose={key => void chooseSsh(key)} />}
        </>}
        <label>{t('Connection timeout (seconds)')}<input type="number" min={3} max={120} value={draft.connectTimeoutSeconds ?? 10} onChange={event => update('connectTimeoutSeconds', Number(event.target.value))} /></label>
        </>}
        <label>{t('Query timeout (seconds)')}<input type="number" min={10} max={86400} value={draft.queryTimeoutSeconds ?? 120} onChange={event => update('queryTimeoutSeconds', Number(event.target.value))} /></label>
        <label>{copy.environment}<select value={draft.environment} onChange={event => update('environment', event.target.value as Environment)}>{Object.entries(environmentLabels).map(([value, label]) => <option key={value} value={value}>{t(label)}</option>)}</select></label>
        {environmentChange && <label className="wide-field">{t('Type {name} to confirm the environment change').replace('{name}', () => requestedName)}
          <input value={targetConfirmation} onChange={event => setTargetConfirmation(event.target.value)} /></label>}
        <label className="check-field wide-field"><input type="checkbox" checked={draft.saveHistory} onChange={event => update('saveHistory', event.target.checked)} /> {t('Save query history for this connection')}</label>
        <label className="check-field wide-field"><input type="checkbox" checked={draft.gridReadOnly ?? false} onChange={event => update('gridReadOnly', event.target.checked)} /> {t('Open table data read-only')}</label>
      </fieldset>
      {entra && <EntraSignIn login={login} disabled={!!pending} canRemember={canRemember} remember={rememberEntra} setRemember={setRememberEntra}
        required={needsSignIn}
        onStart={startEntra} onForget={profile?.entra && onForgetEntra ? () => void forgetCurrentEntra() : undefined} credentialHint={credentialHint} />}
      <div className="dialog-feedback" aria-live="polite">
        {error && <p role="alert" className="notice-error">{error}</p>}
        {connected && <p className="notice-success"><CheckCircle2 size={15} /> {copy.testSuccess} {connected.database} · {engineNames[engine]} {connected.serverVersion}</p>}
      </div>
      <footer className="dialog-footer"><div><button type="button" className="quiet-button" disabled={working || needsSignIn || !!login.verified} onClick={() => void submit('test')}>{pending === 'test' && <LoaderCircle size={15} className="spin" />}{pending === 'test' ? copy.testing : copy.test}</button>
        {profile && onSafety && <button type="button" className="quiet-button" disabled={working} onClick={() => onSafety(profile.id)}>{t('Connection safety')}</button>}
        {profile && onRemove && <button ref={remove} type="button" className="quiet-button notice-error" disabled={working} onClick={() => void removeCurrent()}>{t('Remove connection…')}</button>}</div><div><button type="button" className="quiet-button" disabled={working} onClick={onClose}>{copy.cancel}</button><button ref={save} className="primary-button" disabled={working || needsSignIn || (environmentChange && targetConfirmation !== requestedName)}>{pending === 'save' ? copy.saving : copy.save}</button></div></footer>
    </form>
  </dialog>;
}
