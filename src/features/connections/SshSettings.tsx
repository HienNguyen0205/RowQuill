import { ShieldCheck } from 'lucide-react';
import type { SshConfig } from '../../ipc/contracts';
import { useMessage } from '../../app/strings';

export function SshSettings({ config, onChange, password, onPassword, canRemember, remember, onRemember, forget, onForget, saved, onChoose }: {
  config?: SshConfig | null; onChange: (value: SshConfig | null) => void; password: string; onPassword: (value: string) => void;
  canRemember: boolean; remember: boolean; onRemember: (value: boolean) => void; forget: boolean; onForget: (value: boolean) => void;
  saved: boolean; onChoose: (privateKey: boolean) => void;
}) {
  const t = useMessage();
  return <details className="ssh-settings wide-field" open={config ? true : undefined}>
    <summary><ShieldCheck size={15} /> {t('SSH tunnel')}{config && <small>{config.host || t('Configure SSH')}</small>}</summary>
    <div className="ssh-fields">
      <label className="check-field wide-field"><input type="checkbox" checked={!!config} onChange={event => onChange(event.target.checked ? { host: '', port: 22, user: '', knownHosts: '', auth: { method: 'password' } } : null)} /> {t('Use an SSH tunnel')}</label>
      {config && <>
        <label>{t('SSH host')}<input value={config.host} onChange={event => onChange({ ...config, host: event.target.value })} /></label>
        <label>{t('SSH port')}<input type="number" min={1} max={65535} value={config.port || ''} onChange={event => onChange({ ...config, port: Number(event.target.value) })} /></label>
        <label>{t('SSH user')}<input value={config.user} onChange={event => onChange({ ...config, user: event.target.value })} /></label>
        <label>{t('SSH authentication')}<select value={config.auth.method} onChange={event => { onPassword(''); onChange({ ...config, auth: event.target.value === 'password' ? { method: 'password' } : { method: 'privateKey', path: '' } }); }}>
          <option value="password">{t('Password')}</option><option value="privateKey">{t('Private key')}</option>
        </select></label>
        <div className="wide-field tls-note"><button type="button" className="quiet-button" onClick={() => onChoose(false)}>{t('Choose known_hosts')}</button>{config.knownHosts && <small className="file-path" title={config.knownHosts}>{config.knownHosts}</small>}</div>
        {config.auth.method === 'privateKey' && <div className="wide-field tls-note"><button className="quiet-button" type="button" onClick={() => onChoose(true)}>{t('Choose private key')}</button>{config.auth.path && <small className="file-path" title={config.auth.path}>{config.auth.path}</small>}</div>}
        <label className="wide-field">{t(config.auth.method === 'password' ? 'SSH password' : 'Private key passphrase')}<input type="password" autoComplete="new-password" value={password} onChange={event => onPassword(event.target.value)} /></label>
        {(canRemember || (saved && !password)) && <label className="check-field wide-field"><input type="checkbox" checked={password ? remember : forget} disabled={!password && !saved} onChange={event => password ? onRemember(event.target.checked) : onForget(event.target.checked)} /> {t(!password && saved ? 'Forget saved SSH credential' : 'Remember SSH credential')}</label>}
        <small className="wide-field">{t('PostgreSQL TLS still verifies the database hostname.')}</small>
      </>}
    </div>
  </details>;
}
