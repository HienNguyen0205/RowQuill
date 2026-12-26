import { CheckCircle2, Database, LoaderCircle, ShieldCheck, X } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import { errorMessage, type ConnectionProfile, type ConnectionTest, type CredentialChange, type Environment } from '../../ipc/contracts';
import { connectionCopy, environmentLabels, newConnection, sameSshCredentialScope } from './connections';
import { SshSettings } from './SshSettings';
import { useMessage } from '../../app/strings';

interface Props {
  profile: ConnectionProfile | null;
  onClose: () => void;
  onSave: (profile: ConnectionProfile, credential: CredentialChange, sshCredential?: CredentialChange) => Promise<unknown>;
  onTest: (profile: ConnectionProfile, password?: string, sshPassword?: string) => Promise<ConnectionTest>;
  onOpenCa: () => Promise<string | null>;
  onChooseSsh?: (privateKey: boolean) => Promise<string | null>;
}

export function ConnectionDialog({ profile, onClose, onSave, onTest, onOpenCa, onChooseSsh }: Props) {
  const t = useMessage();
  const copy = Object.fromEntries(Object.entries(connectionCopy).map(([key, text]) => [key, t(text)])) as Record<keyof typeof connectionCopy, string>;
  const [draft, setDraft] = useState(() => profile ? { ...profile } : newConnection());
  const [password, setPassword] = useState('');
  const [remember, setRemember] = useState(false);
  const [forget, setForget] = useState(false);
  const [sshPassword, setSshPassword] = useState('');
  const [rememberSsh, setRememberSsh] = useState(false);
  const [forgetSsh, setForgetSsh] = useState(false);
  const [pending, setPending] = useState<'test' | 'save' | null>(null);
  const [error, setError] = useState('');
  const [result, setResult] = useState<ConnectionTest | null>(null);
  const dialog = useRef<HTMLDialogElement>(null);

  useEffect(() => {
    const active = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const element = dialog.current;
    if (element && typeof element.showModal === 'function') element.showModal();
    else element?.setAttribute('open', '');
    element?.querySelector('input')?.focus();
    return () => { element?.close?.(); active?.focus(); };
  }, []);

  function update<K extends keyof ConnectionProfile>(key: K, value: ConnectionProfile[K]) {
    setDraft(current => ({ ...current, [key]: value }));
    setError('');
    setResult(null);
  }

  function updateSsh(value: ConnectionProfile['ssh']) {
    if (!sameSshCredentialScope(draft.ssh, value)) { setSshPassword(''); setRememberSsh(false); setForgetSsh(false); }
    update('ssh', value);
  }

  async function submit(kind: 'test' | 'save') {
    const cleaned = { ...draft, label: draft.label.trim(), host: draft.host.trim(), group: draft.group?.trim() || null,
      ssh: draft.ssh ? { ...draft.ssh, host: draft.ssh.host.trim(), user: draft.ssh.user.trim() } : null };
    if (!cleaned.label || !cleaned.host || !cleaned.database.trim() || !cleaned.user.trim() ||
        !Number.isInteger(cleaned.port) || cleaned.port < 1 || cleaned.port > 65535) {
      setError(t(copy.profileError));
      return;
    }
    setPending(kind);
    setError('');
    setResult(null);
    try {
      const credentialChanged = !sameSshCredentialScope(profile?.ssh, cleaned.ssh);
      if (kind === 'test') setResult(await onTest(cleaned, password || (forget ? '' : undefined), sshPassword || (forgetSsh || credentialChanged ? '' : undefined)));
      else {
        const credential: CredentialChange = password ? { kind: 'set', password, remember } : { kind: forget ? 'forget' : 'keep' };
        const sshCredential: CredentialChange = cleaned.ssh && sshPassword ? { kind: 'set', password: sshPassword, remember: rememberSsh } : { kind: forgetSsh || credentialChanged ? 'forget' : 'keep' };
        await onSave(cleaned, credential, sshCredential);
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
  return <dialog ref={dialog} className="connection-dialog" aria-labelledby="connection-title" onCancel={event => { event.preventDefault(); if (!pending) onClose(); }}>
    <header className="dialog-header"><span className="section-icon"><Database size={20} /></span><div><h2 id="connection-title">{title}</h2><p>{t(copy.description)}</p></div><button className="icon-button" aria-label={t(copy.close)} disabled={!!pending} onClick={onClose}><X size={17} /></button></header>
    <form onSubmit={event => { event.preventDefault(); void submit('save'); }} noValidate>
      <fieldset disabled={!!pending} className="connection-fields">
        <label>{copy.name}<input value={draft.label} onChange={event => update('label', event.target.value)} /></label>
        <label>{copy.group}<input value={draft.group ?? ''} onChange={event => update('group', event.target.value)} placeholder={t('Optional')} /></label>
        <label>{copy.host}<input value={draft.host} onChange={event => update('host', event.target.value)} /></label>
        <label>{copy.port}<input value={draft.port || ''} type="number" min={1} max={65535} onChange={event => update('port', Number(event.target.value))} /></label>
        <label>{copy.database}<input value={draft.database} onChange={event => update('database', event.target.value)} /></label>
        <label>{copy.user}<input value={draft.user} onChange={event => update('user', event.target.value)} /></label>
        <label className="wide-field">{copy.password}<input type="password" value={password} autoComplete="new-password" placeholder={profile ? copy.keepPassword : undefined} onChange={event => { setPassword(event.target.value); setForget(false); setResult(null); }} /></label>
        <label className="check-field wide-field"><input type="checkbox" checked={password ? remember : forget} onChange={event => password ? setRemember(event.target.checked) : setForget(event.target.checked)} disabled={!password && !profile} /> {profile && !password ? copy.forget : copy.remember}<small>{copy.credentialsHint}</small></label>
        <label className="check-field wide-field"><input type="checkbox" checked={draft.saveHistory} onChange={event => update('saveHistory', event.target.checked)} /> {t('Save query history for this connection')}</label>
        <label className="check-field wide-field"><input type="checkbox" checked={draft.gridReadOnly ?? false} onChange={event => update('gridReadOnly', event.target.checked)} /> {t('Open table data read-only')}</label>
        <label>{copy.tls}<select value={draft.tls.mode} onChange={event => update('tls', event.target.value === 'disabled' ? { mode: 'disabled' } : { mode: 'verifyFull' })}><option value="verifyFull">{copy.verify}</option><option value="disabled">{copy.disable}</option></select></label>
        <label>{copy.environment}<select value={draft.environment} onChange={event => update('environment', event.target.value as Environment)}>{Object.entries(environmentLabels).map(([value, label]) => <option key={value} value={value}>{t(label)}</option>)}</select></label>
        <div className="wide-field tls-note">
          {draft.tls.mode === 'verifyFull' ? <><ShieldCheck size={15} /><button type="button" className="quiet-button" onClick={() => void chooseCa()}>{copy.caFile}</button>{draft.tls.caPem && <button type="button" className="quiet-button" onClick={() => update('tls', { mode: 'verifyFull' })}>{copy.removeCa}</button>}</> : <span className="notice-warning">{copy.insecure}</span>}
        </div>
        <label>{t('Connection timeout (seconds)')}<input type="number" min={3} max={120} value={draft.connectTimeoutSeconds ?? 10} onChange={event => update('connectTimeoutSeconds', Number(event.target.value))} /></label>
        {onChooseSsh && <SshSettings config={draft.ssh} onChange={updateSsh} password={sshPassword} onPassword={value => { setSshPassword(value); setForgetSsh(false); setResult(null); }} remember={rememberSsh} onRemember={setRememberSsh} forget={forgetSsh} onForget={setForgetSsh} saved={!!profile?.ssh && sameSshCredentialScope(profile.ssh, draft.ssh)} onChoose={key => void chooseSsh(key)} />}
      </fieldset>
      <div className="dialog-feedback" aria-live="polite">
        {error && <p role="alert" className="notice-error">{error}</p>}
        {result && <p className="notice-success"><CheckCircle2 size={15} /> {copy.testSuccess} {result.database} · PostgreSQL {result.serverVersion}</p>}
      </div>
      <footer className="dialog-footer"><button type="button" className="quiet-button" disabled={!!pending} onClick={() => void submit('test')}>{pending === 'test' && <LoaderCircle size={15} className="spin" />}{pending === 'test' ? copy.testing : copy.test}</button><div><button type="button" className="quiet-button" disabled={!!pending} onClick={onClose}>{copy.cancel}</button><button className="primary-button" disabled={!!pending}>{pending === 'save' ? copy.saving : copy.save}</button></div></footer>
    </form>
  </dialog>;
}
