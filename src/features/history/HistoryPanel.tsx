import { Clock3, Search, Trash2, X } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import * as ipc from '../../ipc/client';
import { errorMessage, type ConnectionProfile, type HistoryItem } from '../../ipc/contracts';
import { useMessage } from '../../app/strings';

export function HistoryPanel({ profiles, initialConnection, onClose, onOpen }: { profiles: ConnectionProfile[]; initialConnection?: string; onClose: () => void; onOpen: (item: HistoryItem) => void }) {
  const [connection, setConnection] = useState(initialConnection ?? '');
  const [query, setQuery] = useState('');
  const [items, setItems] = useState<HistoryItem[]>([]);
  const [cursor, setCursor] = useState<number | null>(null);
  const [loading, setLoading] = useState(true);
  const [warning, setWarning] = useState('');
  const [confirm, setConfirm] = useState(false);
  const request = useRef(0);
  const dialog = useRef<HTMLDialogElement>(null);
  const t = useMessage();

  useEffect(() => {
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const element = dialog.current;
    if (element?.showModal) element.showModal(); else element?.setAttribute('open', '');
    element?.querySelector('input')?.focus();
    return () => { request.current++; element?.close?.(); previous?.focus(); };
  }, []);

  async function load(after?: number) {
    const id = ++request.current;
    setLoading(true); setWarning('');
    try {
      const page = await ipc.listHistory(connection || undefined, after, query);
      if (request.current !== id) return;
      setItems(previous => after ? [...previous, ...page.items] : page.items);
      setCursor(page.nextCursor);
    } catch (problem) { if (request.current === id) setWarning(errorMessage(problem)); }
    finally { if (request.current === id) setLoading(false); }
  }

  useEffect(() => {
    setItems([]); setCursor(null); setLoading(true); setConfirm(false);
    const timer = window.setTimeout(() => void load(), 100);
    return () => { request.current++; window.clearTimeout(timer); };
  }, [connection, query]);

  async function clear() {
    setConfirm(false);
    try { await ipc.clearHistory(connection || undefined); await load(); }
    catch (problem) { setWarning(errorMessage(problem)); }
  }

  return <dialog ref={dialog} className="connection-dialog history-dialog" aria-label={t('Query history')} onCancel={event => { event.preventDefault(); onClose(); }}>
    <header className="dialog-header"><span className="section-icon"><Clock3 size={19} /></span><div><h2>{t('Query history')}</h2><p>{t('Open a previous statement in a new draft.')}</p></div><button className="icon-button" aria-label={t('Close history')} onClick={onClose}><X size={17} /></button></header>
    <div className="history-controls"><label className="grid-filter"><Search size={14} /><input aria-label={t('Search history')} value={query} placeholder={t('Find SQL in history')} onChange={event => setQuery(event.target.value)} /></label><select className="profile-select" aria-label={t('History connection')} value={connection} onChange={event => setConnection(event.target.value)}><option value="">{t('All connections')}</option>{profiles.map(profile => <option key={profile.id} value={profile.id}>{profile.label}</option>)}</select><button className="quiet-button" onClick={() => setConfirm(value => !value)}><Trash2 size={14} /> {t('Clear history')}</button></div>
    <p className="history-message">{t('Statements that mention a password are not saved. The newest 5,000 statements are kept.')}</p>
    {confirm && <div className="history-confirm"><span>{t('Clear all history for {connection}?').replace('{connection}', () => (connection ? profiles.find(profile => profile.id === connection)?.label : t('all connections')) ?? '')}</span><button className="quiet-button" onClick={() => setConfirm(false)}>{t('Cancel')}</button><button className="primary-button" onClick={() => void clear()}>{t('Clear')}</button></div>}
    {warning && <p className="history-message notice-error" role="alert">{warning}</p>}
    {!items.length && <p className="history-message" role="status">{t(loading ? 'Loading history…' : 'No matching statements.')}</p>}
    <ul className="history-list">{items.map(item => <li key={item.id}><button type="button" className="history-item" onClick={() => onOpen(item)}><span><strong>{item.connectionLabel}</strong><time dateTime={new Date(item.startedAt).toISOString()}>{new Date(item.startedAt).toLocaleString()}</time></span><code>{item.sql.length > 240 ? `${item.sql.slice(0, 240)}…` : item.sql}</code></button></li>)}</ul>
    {cursor !== null && <footer className="dialog-footer"><button className="quiet-button" disabled={loading} onClick={() => void load(cursor)}>{t(loading ? 'Loading…' : 'Load earlier statements')}</button></footer>}
  </dialog>;
}
