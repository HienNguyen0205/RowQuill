import { Shield, X } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import { useMessage } from '../../app/strings';
import * as ipc from '../../ipc/client';
import { errorMessage, type ConnectionProfile, type ReleasedData, type SafetySettings, type SafetyStatus, type TargetAction } from '../../ipc/contracts';
import { engineOf } from './connections';
import { MaskRules } from './MaskRules';
import { lockTime } from './ProductionLock';

const trustLabels = {
  unverified: 'Target not yet confirmed', limited: 'Limited verification', verified: 'Verified target', changed: 'Target changed',
};

const changeLabels = {
  engine: 'Database engine', endpoint: 'Server address', database: 'Database', user: 'User', ssh: 'SSH settings',
  file: 'SQLite file path', identity: 'Server or file identity',
};

export function SafetySettingsDialog({ profile, onClose, onSaved, onReleased }: {
  profile: ConnectionProfile;
  onClose: () => void;
  onSaved: (settings: SafetySettings) => void;
  onReleased: (data: ReleasedData) => void;
}) {
  const t = useMessage();
  const dialog = useRef<HTMLDialogElement>(null);
  const [status, setStatus] = useState<SafetyStatus>();
  const [settings, setSettings] = useState<SafetySettings>();
  const [targetName, setTargetName] = useState('');
  const [minutes, setMinutes] = useState(5);
  const [busy, setBusy] = useState(false);
  const acting = useRef(false);
  const [problem, setProblem] = useState('');
  const isProduction = profile.environment === 'production';
  const remaining = status?.remainingMs ?? 0;
  const trusted = status?.trust === 'limited' || status?.trust === 'verified';

  useEffect(() => {
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const element = dialog.current;
    if (element?.showModal) element.showModal(); else element?.setAttribute('open', '');
    let live = true;
    async function refresh() {
      try {
        const value = await ipc.safetyStatus(profile.id);
        if (live && !acting.current) setStatus(value);
      } catch (error) {
        if (live && !acting.current) setProblem(errorMessage(error));
      }
    }
    void ipc.safetySettings(profile.id).then(value => { if (live) setSettings(value); })
      .catch(error => { if (live) setProblem(errorMessage(error)); });
    void refresh();
    const timer = window.setInterval(() => void refresh(), 1000);
    return () => { live = false; window.clearInterval(timer); element?.close?.(); previous?.focus(); };
  }, [profile.id]);

  async function changeTarget(action: TargetAction) {
    setBusy(true); acting.current = true; setProblem('');
    try {
      setStatus(await ipc.safetyTarget(profile.id, action));
      if (action.kind === 'unlock') setTargetName('');
    } catch (error) {
      setProblem(errorMessage(error));
    } finally { acting.current = false; setBusy(false); }
  }

  async function release(keep: boolean) {
    if (!keep && !window.confirm(t('Delete the hidden history, plans and drafts of this connection?'))) return;
    setBusy(true); acting.current = true; setProblem('');
    try {
      onReleased(await ipc.releaseHiddenData(profile.id, keep));
      setStatus(await ipc.safetyStatus(profile.id));
    } catch (error) { setProblem(errorMessage(error)); }
    finally { acting.current = false; setBusy(false); }
  }

  async function save() {
    if (!settings) return;
    setBusy(true); setProblem('');
    try {
      await ipc.saveSafetySettings(profile.id, settings);
      onSaved(settings);
    } catch (error) { setProblem(errorMessage(error)); }
    finally { setBusy(false); }
  }

  return <dialog ref={dialog} className="connection-dialog safety-dialog" aria-label={t('Connection safety')}
    onCancel={event => { event.preventDefault(); if (!busy) onClose(); }}>
    <header className="dialog-header"><span className="section-icon"><Shield size={18} /></span>
      <div><h2>{t('Connection safety')}</h2><p>{profile.label} · {engineOf(profile) === 'sqlite' ? profile.database : `${profile.host}:${profile.port}/${profile.database}`}</p></div>
      <button type="button" className="icon-button" disabled={busy} aria-label={t('Close')} onClick={onClose}><X size={17} /></button>
    </header>
    <div className="safety-content">
      <section aria-label={t('Connection fingerprint')}>
        <h3>{t('Connection fingerprint')}</h3>
        {status && <p>{t(trustLabels[status.trust])}</p>}
        {status && !status.physicalIdentity && (status.probeId || status.trust === 'limited') &&
          <p>{t('The server or file did not provide a physical identifier. Verification is limited to the connection details.')}</p>}
        {!!status?.changes.length && <ul>{status.changes.map(change => <li key={change}>{t(changeLabels[change])}</li>)}</ul>}
        {!!status?.sharedProfiles.length && <p className="notice-warning">{t('Another profile uses this verified target with a different environment.')}</p>}
        <div className="safety-actions">
          <button type="button" className="quiet-button" disabled={busy} onClick={() => void changeTarget({ kind: 'test' })}>{t('Test target')}</button>
          <button type="button" className="quiet-button" disabled={busy || !status?.probeId}
            onClick={() => { if (status?.probeId) void changeTarget({ kind: 'trust', probeId: status.probeId }); }}>{t('Trust tested target')}</button>
        </div>
      </section>
      {isProduction && <section aria-label={t('Production lock')}>
        <h3>{t('Production lock')}</h3>
        {remaining > 0 ? <div className="safety-actions"><span>{t('Production unlocked')} · {lockTime(remaining)}</span>
          <button type="button" className="quiet-button" disabled={busy} onClick={() => void changeTarget({ kind: 'lock' })}>{t('Lock now')}</button>
        </div> : <fieldset className="connection-fields" disabled={busy || !trusted}>
          <label>{t('Type the connection name to unlock')}<input value={targetName} onChange={event => setTargetName(event.target.value)} /></label>
          <label>{t('Unlock duration (minutes)')}<select value={minutes} onChange={event => setMinutes(Number(event.target.value))}>
            {[5, 10, 15].map(value => <option key={value}>{value}</option>)}
          </select></label>
          <button type="button" className="primary-button" disabled={targetName !== profile.label}
            onClick={() => void changeTarget({ kind: 'unlock', targetName, minutes })}>{t('Unlock production')}</button>
        </fieldset>}
      </section>}
      {status?.reviewRequired && <section aria-label={t('Hidden SQL')}>
        <h3>{t('Hidden SQL')}</h3>
        <p>{t('Saved history, plans and drafts can contain values that the new masking rules cover. They stay hidden until you decide.')}</p>
        <div className="safety-actions">
          <button type="button" className="quiet-button" disabled={busy} onClick={() => void release(true)}>{t('Show hidden SQL')}</button>
          <button type="button" className="quiet-button" disabled={busy} onClick={() => void release(false)}>{t('Delete hidden SQL')}</button>
        </div>
      </section>}
      {settings && <fieldset className="connection-fields" disabled={busy}>
        <label>{t('Affected rows warning threshold')}<input type="number" value={settings.affectedRowsLimit ?? ''}
          min={1} placeholder={t('Off')} onChange={event => setSettings({ ...settings, affectedRowsLimit: event.target.value === '' ? null : Number(event.target.value) })} /></label>
        <label>{t('Idle transaction warning (minutes)')}<input type="number" value={settings.idleMinutes} min={1} max={60}
          onChange={event => setSettings({ ...settings, idleMinutes: Number(event.target.value) })} /></label>
        <label className="check-field wide-field"><input type="checkbox" checked={settings.auditEnabled}
          onChange={event => setSettings({ ...settings, auditEnabled: event.target.checked })} />{t('Record local audit events')}</label>
        <div className="wide-field"><MaskRules policy={settings.masking} onChange={masking => setSettings({ ...settings, masking })} /></div>
        <label className="check-field wide-field"><input type="checkbox"
          checked={settings.allowOriginalBackup ?? (!isProduction && !settings.masking)}
          onChange={event => setSettings({ ...settings, allowOriginalBackup: event.target.checked })} />{t('Allow backups with original data')}</label>
      </fieldset>}
      {problem && <p className="notice-error" role="alert">{problem}</p>}
    </div>
    <footer className="dialog-footer"><div /><div>
      <button type="button" className="quiet-button" disabled={busy} onClick={onClose}>{t('Close')}</button>
      <button type="button" className="primary-button" disabled={busy || !settings} onClick={() => void save()}>{t('Save safety settings')}</button>
    </div></footer>
  </dialog>;
}
