import { ClipboardList, RefreshCw, X } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import { useMessage } from '../../app/strings';
import * as ipc from '../../ipc/client';
import { errorMessage, type AuditFilter, type AuditItem, type AuditOperation, type AuditOutcome, type ConnectionProfile } from '../../ipc/contracts';
import { localHistoryRange } from './HistoryPanel';

const operations: Record<AuditOperation, string> = {
  backup: 'Backup', restore: 'Restore', transfer: 'Data transfer', generate: 'Data generator',
  sql: 'SQL statement', script: 'SQL script', grid: 'Table edits', import: 'Import',
  analyze: 'Analyze', debugger: 'Debugger', commit: 'Commit', unlock: 'Unlock production',
};
const outcomes: Record<AuditOutcome, string> = {
  unknown: 'Unknown', approved: 'Approved', blocked: 'Blocked',
  succeeded: 'Succeeded', failed: 'Failed', cancelled: 'Cancelled',
};

export function AuditPanel({ profiles, onClose }: { profiles: ConnectionProfile[]; onClose: () => void }) {
  const t = useMessage();
  const [connection, setConnection] = useState('');
  const [operation, setOperation] = useState<AuditOperation | ''>('');
  const [outcome, setOutcome] = useState<AuditOutcome | ''>('');
  const [from, setFrom] = useState('');
  const [through, setThrough] = useState('');
  const [items, setItems] = useState<AuditItem[]>([]);
  const [before, setBefore] = useState<number | null>(null);
  const [revision, setRevision] = useState(0);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState('');
  const request = useRef(0);
  const dialog = useRef<HTMLDialogElement>(null);
  const filter: AuditFilter = { profileId: connection || undefined, operation: operation || undefined,
    outcome: outcome || undefined, ...localHistoryRange(from, through) };
  const invalid = !!(from && through && from > through);
  useEffect(() => {
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const element = dialog.current;
    if (element?.showModal) element.showModal(); else element?.setAttribute('open', '');
    return () => { element?.close?.(); previous?.focus(); };
  }, []);

  async function load(cursor?: number) {
    const id = ++request.current;
    setBusy(true); setProblem('');
    try {
      const page = await ipc.listAudit({ ...filter, before: cursor });
      if (id !== request.current) return;
      setItems(current => cursor === undefined ? page.items : [...current, ...page.items]);
      setBefore(page.nextBefore);
    } catch (error) { if (id === request.current) setProblem(errorMessage(error)); }
    finally { if (id === request.current) setBusy(false); }
  }

  useEffect(() => {
    setItems([]); setBefore(null);
    if (!invalid) void load();
    else setBusy(false);
    return () => { request.current++; };
  }, [connection, operation, outcome, from, through, revision]);

  async function exportItems() {
    setProblem(''); setBusy(true);
    try { await ipc.exportAudit(filter); }
    catch (error) { setProblem(errorMessage(error)); }
    finally { setBusy(false); }
  }

  async function clear() {
    const prompt = connection ? 'Clear this connection’s local audit log?' : 'Clear all local audit events?';
    if (!window.confirm(t(prompt))) return;
    setProblem(''); setBusy(true);
    try { await ipc.clearAudit(connection || undefined); setRevision(value => value + 1); }
    catch (error) { setProblem(errorMessage(error)); }
    finally { setBusy(false); }
  }

  return <dialog ref={dialog} className="connection-dialog history-dialog" aria-label={t('Local audit log')}
    onCancel={event => { event.preventDefault(); onClose(); }}>
    <header className="dialog-header"><span className="section-icon"><ClipboardList size={18} /></span>
      <div><h2>{t('Local audit log')}</h2><p>{t('Keeps up to 10,000 events for 30 days.')}</p></div>
      <button type="button" className="icon-button" aria-label={t('Close')} onClick={onClose}><X size={17} /></button>
    </header>
    <div className="history-controls">
      <select className="profile-select" aria-label={t('Audit connection')} value={connection} onChange={event => setConnection(event.target.value)}>
        <option value="">{t('All connections')}</option>
        {profiles.map(item => <option key={item.id} value={item.id}>{item.label}</option>)}
      </select>
      <select className="profile-select" aria-label={t('Audit operation')} value={operation} onChange={event => setOperation(event.target.value as AuditOperation | '')}>
        <option value="">{t('All operations')}</option>
        {Object.entries(operations).map(([value, label]) => <option key={value} value={value}>{t(label)}</option>)}
      </select>
      <select className="profile-select" aria-label={t('Audit outcome')} value={outcome} onChange={event => setOutcome(event.target.value as AuditOutcome | '')}>
        <option value="">{t('All statuses')}</option>
        {Object.entries(outcomes).map(([value, label]) => <option key={value} value={value}>{t(label)}</option>)}
      </select>
    </div>
    <div className="history-controls history-dates">
      <label>{t('From date')} <input type="date" value={from} max={through || undefined} onChange={event => setFrom(event.target.value)} /></label>
      <label>{t('Through date')} <input type="date" value={through} min={from || undefined} onChange={event => setThrough(event.target.value)} /></label>
      <button type="button" className="icon-button" aria-label={t('Refresh audit log')} disabled={busy || invalid} onClick={() => setRevision(value => value + 1)}><RefreshCw size={14} /></button>
    </div>
    {invalid && <p className="history-message notice-error" role="alert">{t('Choose an end date on or after the start date.')}</p>}
    {problem && <p className="history-message notice-error" role="alert">{problem}</p>}
    {!items.length && !invalid && <p role="status" className="history-message">{t(busy ? 'Loading audit log…' : 'No matching audit events.')}</p>}
    <ul className="history-list">{items.map(item => <li key={item.id} className="audit-event">
      <span><strong>{t(operations[item.operation])}</strong><time dateTime={new Date(item.occurredAt).toISOString()}>{new Date(item.occurredAt).toLocaleString()}</time></span>
      <span className="history-metrics">
        <span>{profiles.find(profile => profile.id === item.profileId)?.label ?? item.profileId}</span>
        <span>{t(outcomes[item.outcome])}</span>
        {item.reviewed && <span>{t('Reviewed before running')}</span>}
        {item.durationMs != null && <span>{item.durationMs} ms</span>}
        {item.affectedRows != null && <span>{t('Rows affected')} {item.affectedRows}</span>}
      </span>
    </li>)}</ul>
    <footer className="dialog-footer">
      <div><button type="button" className="quiet-button" disabled={busy} onClick={() => void clear()}>{t('Clear audit log')}</button></div>
      <div>
        {before != null && <button type="button" className="quiet-button" disabled={busy} onClick={() => void load(before)}>{t('Load more')}</button>}
        <button type="button" className="quiet-button" disabled={busy || invalid} onClick={() => void exportItems()}>{t('Export audit log')}</button>
      </div>
    </footer>
  </dialog>;
}
