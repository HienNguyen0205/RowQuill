import { Clock3, RefreshCw, Search, Trash2, X } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import * as ipc from '../../ipc/client';
import { errorMessage, type ConnectionProfile, type HistoryCursor, type HistoryFilter, type HistoryItem, type HistoryStatus } from '../../ipc/contracts';
import { useMessage } from '../../app/strings';

const statusLabels: Record<HistoryStatus, string> = {
  pending: 'Running', succeeded: 'Succeeded', failed: 'Failed', cancelled: 'Cancelled',
  timedOut: 'Timed out', disconnected: 'Disconnected', interrupted: 'Interrupted',
};

export function localHistoryRange(from: string, through: string) {
  const start = from ? new Date(`${from}T00:00:00`).getTime() : undefined;
  const end = through ? new Date(`${through}T00:00:00`) : undefined;
  return { from: start, until: end?.setDate(end.getDate() + 1) };
}

export function HistoryPanel({ profiles, initialConnection, onClose, onOpen }: { profiles: ConnectionProfile[]; initialConnection?: string; onClose: () => void; onOpen: (item: HistoryItem) => void }) {
  const [connection, setConnection] = useState(initialConnection ?? '');
  const [query, setQuery] = useState('');
  const [from, setFrom] = useState('');
  const [through, setThrough] = useState('');
  const [status, setStatus] = useState<HistoryStatus | ''>('');
  const [items, setItems] = useState<HistoryItem[]>([]);
  const [cursor, setCursor] = useState<HistoryCursor | null>(null);
  const [loading, setLoading] = useState(true);
  const [clearing, setClearing] = useState(false);
  const [refresh, setRefresh] = useState(0);
  const [warning, setWarning] = useState('');
  const [confirm, setConfirm] = useState(false);
  const request = useRef(0);
  const dialog = useRef<HTMLDialogElement>(null);
  const t = useMessage();
  const filter: HistoryFilter = { connectionId: connection || undefined, query, status: status || undefined, ...localHistoryRange(from, through) };
  const invalidRange = (Boolean(from) && !Number.isFinite(filter.from)) ||
    (Boolean(through) && !Number.isFinite(filter.until)) ||
    Boolean(from && through && from > through);
  const filtered = Boolean(connection || query.trim() || status || from || through);

  useEffect(() => {
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const element = dialog.current;
    if (element?.showModal) element.showModal(); else element?.setAttribute('open', '');
    element?.querySelector('input')?.focus();
    return () => { request.current++; element?.close?.(); previous?.focus(); };
  }, []);

  async function load(after?: HistoryCursor) {
    const id = ++request.current;
    setLoading(true); setWarning('');
    try {
      const page = await ipc.listHistory(filter, after);
      if (request.current !== id) return;
      setItems(previous => after ? [...previous, ...page.items] : page.items);
      setCursor(page.nextCursor);
    } catch (problem) { if (request.current === id) setWarning(errorMessage(problem)); }
    finally { if (request.current === id) setLoading(false); }
  }

  useEffect(() => {
    setItems([]); setCursor(null); setLoading(true); setConfirm(false);
    if (invalidRange) { setLoading(false); return; }
    const timer = window.setTimeout(() => void load(), 100);
    return () => { request.current++; window.clearTimeout(timer); };
  }, [connection, query, from, through, status, refresh]);

  async function clear() {
    setConfirm(false); setClearing(true);
    try { await ipc.clearHistory(filter); setRefresh(value => value + 1); }
    catch (problem) { setWarning(errorMessage(problem)); }
    finally { setClearing(false); }
  }

  return <dialog ref={dialog} className="connection-dialog history-dialog" aria-label={t('Query history')} onCancel={event => { event.preventDefault(); onClose(); }}>
    <header className="dialog-header"><span className="section-icon"><Clock3 size={19} /></span><div><h2>{t('Query history')}</h2><p>{t('Open a previous statement in a new draft.')}</p></div><button className="icon-button" aria-label={t('Close history')} onClick={onClose}><X size={17} /></button></header>
    <div className="history-controls">
      <label className="grid-filter"><Search size={14} /><input aria-label={t('Search history')} value={query} placeholder={t('Find SQL in history')} onChange={event => setQuery(event.target.value)} /></label>
      <select className="profile-select" aria-label={t('History connection')} value={connection} onChange={event => setConnection(event.target.value)}>
        <option value="">{t('All connections')}</option>
        {profiles.map(profile => <option key={profile.id} value={profile.id}>{profile.label}</option>)}
      </select>
      <select className="profile-select" aria-label={t('History status')} value={status} onChange={event => setStatus(event.target.value as HistoryStatus | '')}>
        <option value="">{t('All statuses')}</option>
        {Object.entries(statusLabels).map(([id, label]) => <option key={id} value={id}>{t(label)}</option>)}
      </select>
    </div>
    <div className="history-controls history-dates">
      <label>{t('From date')} <input type="date" value={from} max={through || undefined} onChange={event => setFrom(event.target.value)} /></label>
      <label>{t('Through date')} <input type="date" value={through} min={from || undefined} onChange={event => setThrough(event.target.value)} /></label>
      <button className="icon-button" aria-label={t('Refresh history')} title={t('Refresh history')} disabled={loading || clearing || invalidRange} onClick={() => setRefresh(value => value + 1)}><RefreshCw size={14} /></button>
      <button className="quiet-button" disabled={clearing || invalidRange} onClick={() => setConfirm(value => !value)}><Trash2 size={14} /> {t('Clear history')}</button>
    </div>
    <p className="history-message">{t('Query history keeps the newest 5,000 runs and excludes SQL containing passwords.')}</p>
    {confirm && <div className="history-confirm"><span>{t(filtered ? 'Clear all runs matching these filters?' : 'Clear all query history?')}</span><button className="quiet-button" onClick={() => setConfirm(false)}>{t('Cancel')}</button><button className="primary-button" onClick={() => void clear()}>{t('Clear')}</button></div>}
    {warning && <p className="history-message notice-error" role="alert">{warning}</p>}
    {invalidRange && <p className="history-message notice-error" role="alert">{t('Choose an end date on or after the start date.')}</p>}
    {!items.length && !invalidRange && <p className="history-message" role="status">{t(loading ? 'Loading history…' : 'No matching runs.')}</p>}
    <ul className="history-list">{items.map(item => <li key={item.id}>
      <button type="button" className="history-item" onClick={() => onOpen(item)}>
        <span><strong>{item.connectionLabel}</strong><time dateTime={new Date(item.startedAt).toISOString()}>{new Date(item.startedAt).toLocaleString()}</time></span>
        <code>{item.sql.length > 240 ? `${item.sql.slice(0, 240)}…` : item.sql}</code>
        <span className="history-metrics">
          <span>{item.status ? t(statusLabels[item.status]) : '—'}</span>
          <span>{item.durationMs != null ? `${item.durationMs} ms` : '—'}</span>
          <span>{t('Rows shown')} {item.displayedRows ?? '—'}</span>
          <span>{t('Rows affected')} {item.affectedRows ?? '—'}</span>
          {item.truncated && <span>{t('Truncated')}</span>}
          {item.errorCode && <span>{item.errorCode}</span>}
        </span>
      </button>
      {!!item.statements?.length && <details className="history-statements">
        <summary>{t('Statement outcomes')}</summary>
        <ol>{item.statements.map(statement => <li key={statement.index}>{t(statusLabels[statement.status])}</li>)}</ol>
      </details>}
    </li>)}</ul>
    {cursor !== null && <footer className="dialog-footer"><button className="quiet-button" disabled={loading || clearing} onClick={() => void load(cursor)}>{t(loading ? 'Loading…' : 'Load earlier runs')}</button></footer>}
  </dialog>;
}
