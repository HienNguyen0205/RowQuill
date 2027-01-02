import { Archive } from 'lucide-react';
import { useState } from 'react';
import { useMessage } from '../../app/strings';
import { errorMessage, type AppError, type ConnectionProfile } from '../../ipc/contracts';
import { cancelBackup, prepareBackup, runBackup, type BackupManifest, type BackupPreview, type BackupProgress } from '../../ipc/management';
import { TableDialog } from '../table/EditDiff';

export function BackupRestore({ profiles, activeId, onClose }: {
  profiles: ConnectionProfile[]; activeId?: string; onClose: () => void;
}) {
  const t = useMessage();
  const [id, setId] = useState(activeId ?? profiles[0]?.id ?? '');
  const [restore, setRestore] = useState(false);
  const [preview, setPreview] = useState<BackupPreview>();
  const [confirmation, setConfirmation] = useState('');
  const [busy, setBusy] = useState<'prepare' | 'run'>();
  const [progress, setProgress] = useState<BackupProgress>();
  const [result, setResult] = useState<BackupManifest>();
  const [problem, setProblem] = useState('');
  const [log, setLog] = useState('');
  const profile = profiles.find(profile => profile.id === id);
  const allowed = profile && (!restore || ['local', 'development'].includes(profile.environment) && !profile.gridReadOnly && !profile.sqliteReadOnly);

  function reset() {
    setPreview(undefined); setConfirmation(''); setProgress(undefined); setProblem(''); setLog(''); setResult(undefined);
  }
  async function prepare() {
    if (!allowed) return;
    reset(); setBusy('prepare');
    try { setPreview((await prepareBackup(id, restore)) ?? undefined); }
    catch (error) { setProblem(errorMessage(error)); }
    finally { setBusy(undefined); }
  }
  async function run() {
    if (!preview || confirmation !== profile?.label) return;
    setProblem(''); setLog(''); setResult(undefined); setBusy('run');
    try { setResult(await runBackup(preview.id, confirmation, setProgress)); }
    catch (error) { setProblem(errorMessage(error)); setLog((error as Partial<AppError> | null)?.details ?? ''); }
    finally { setBusy(undefined); setPreview(undefined); setConfirmation(''); }
  }
  return <TableDialog title="Backup and restore" className="management-dialog" icon={<Archive size={18} />} busy={!!busy} onClose={onClose}>
    <div className="table-dialog-content management-content">
      <fieldset className="connection-fields" disabled={!!busy}>
        <label>{t('Connection')}<select data-autofocus value={id} onChange={event => { reset(); setId(event.target.value); }}>
          {profiles.map(item => <option key={item.id} value={item.id}>{item.label}</option>)}
        </select></label>
        <label>{t('Operation')}<select value={restore ? 'restore' : 'backup'} onChange={event => { reset(); setRestore(event.target.value === 'restore'); }}>
          <option value="backup">{t('Create backup')}</option><option value="restore">{t('Restore backup')}</option>
        </select></label>
      </fieldset>
      {restore && <p className="notice-warning">{t('A backup can contain executable database statements. Restore only a trusted backup to an empty test destination.')}</p>}
      {!restore && <p className="notice-warning">{t('The backup contains original database values, including masked values.')}</p>}
      {!allowed && <p role="alert" className="notice-warning">{t('Choose an empty local or development destination for restore.')}</p>}
      {preview && <div className="management-result">
        <p>{t('Backup file')} · <code>{preview.archive}</code></p>
        <p>{t('Destination')} · <code>{preview.destination}</code></p>
        <p>{t('Database version')} · {preview.serverVersion} · {t('Tool version')} {preview.toolVersion}</p>
        {preview.sha256 && <p>{'SHA-256'} · <code>{preview.sha256}</code></p>}
        <label className="management-confirm">{t('Type the connection name to confirm')}<input disabled={!!busy} value={confirmation} onChange={event => setConfirmation(event.target.value)} /></label>
      </div>}
      {busy === 'run' && <progress aria-label={t('Backup and restore progress')} value={progress?.total ? progress.total - progress.remaining : undefined} max={progress?.total || undefined} />}
      {result && <p role="status">{t(restore ? 'Restore completed' : 'Backup completed')} · {result.tables} {t('tables')} · SHA-256 · <code>{result.sha256}</code></p>}
      {problem && <p role="alert" className="notice-error">{t(problem)}</p>}
      {log && <pre className="management-sql" aria-label={t('Database client log')}>{log}</pre>}
    </div>
    <footer className="dialog-footer"><div /><div>
      {busy === 'run' ? <button type="button" className="quiet-button" onClick={() => void cancelBackup().catch(error => setProblem(errorMessage(error)))}>{t('Cancel operation')}</button>
        : <button type="button" className="quiet-button" disabled={!!busy} onClick={onClose}>{t('Close')}</button>}
      {preview ? <button type="button" className="primary-button" disabled={!!busy || confirmation !== profile?.label} onClick={() => void run()}>{t(restore ? 'Restore to test destination' : 'Write backup')}</button>
        : <button type="button" className="primary-button" disabled={!!busy || !allowed} onClick={() => void prepare()}>{t('Review backup operation')}</button>}
    </div></footer>
  </TableDialog>;
}
