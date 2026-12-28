import { ArrowUpRight, LoaderCircle, RefreshCw, Search } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import { useMessage } from '../../app/strings';
import { inspectServerActivity } from '../../ipc/client';
import { errorMessage, type ConnectionProfile, type ServerActivity as ActivityReport } from '../../ipc/contracts';
import { engineOf } from '../connections/connections';
import { TableDialog } from '../table/EditDiff';
import './operations.css';

const waitOnly = (item: ActivityReport['sessions'][number]) => item.waitType === 'Lock' || item.blockers.length > 0;

function age(seconds: number | null) {
  if (seconds === null) return '—';
  if (seconds < 60) return `${seconds}s`;
  if (seconds < 3600) return `${Math.floor(seconds / 60)}m ${seconds % 60}s`;
  return `${Math.floor(seconds / 3600)}h ${Math.floor(seconds / 60) % 60}m`;
}

export function ServerActivity({ profiles, activeId, onClose }: {
  profiles: ConnectionProfile[]; activeId?: string; onClose: () => void;
}) {
  const t = useMessage();
  const servers = profiles.filter(profile => engineOf(profile) !== 'sqlite');
  const [id, setId] = useState(servers.find(profile => profile.id === activeId)?.id ?? servers[0]?.id ?? '');
  const [revision, setRevision] = useState(0);
  const [report, setReport] = useState<ActivityReport>();
  const [busy, setBusy] = useState(true);
  const [error, setError] = useState('');
  const [waiting, setWaiting] = useState(false);
  const [query, setQuery] = useState('');
  const [focused, setFocused] = useState('');
  const table = useRef<HTMLTableElement>(null);

  useEffect(() => {
    if (!id) { setBusy(false); return; }
    let active = true;
    setBusy(true); setError('');
    void inspectServerActivity(id).then(value => {
      if (active) {
        setReport(value);
        setFocused(current => value.sessions.some(row => row.id === current) ? current : value.sessions[0]?.id ?? '');
      }
    }).catch(issue => {
      if (active) { setReport(undefined); setFocused(''); setError(errorMessage(issue)); }
    })
      .finally(() => { if (active) setBusy(false); });
    return () => { active = false; };
  }, [id, revision]);

  const rows = (report?.sessions ?? []).filter(row => (!waiting || waitOnly(row)) && [row.id, row.user, row.state, row.waitType, row.waitEvent]
    .some(field => field?.toLowerCase().includes(query.trim().toLowerCase())));
  const selected = rows.find(row => row.id === focused) ?? rows[0];

  function goto(session: string, clearFilters = false) {
    if (clearFilters) { setWaiting(false); setQuery(''); }
    setFocused(session);
    window.requestAnimationFrame(() => {
      const button = [...(table.current?.querySelectorAll<HTMLButtonElement>('[data-session]') ?? [])].find(element => element.dataset.session === session);
      button?.focus();
      button?.scrollIntoView({ block: 'nearest' });
    });
  }

  return <TableDialog title="Sessions and locks" onClose={onClose} className="operations-dialog">
    <div className="activity-content" onKeyDown={event => {
      if (event.key === 'F5') { event.preventDefault(); if (!busy) setRevision(value => value + 1); }
    }}>
      <div className="operations-toolbar">
        <label className="operations-field">{t('Activity connection')}<select data-autofocus value={id} onChange={event => { setReport(undefined); setError(''); setBusy(true); setFocused(''); setId(event.target.value); }}>
          {servers.map(profile => <option key={profile.id} value={profile.id}>{profile.label} · {profile.database}</option>)}
        </select></label>
        <label className="operations-search"><Search size={15} /><input aria-label={t('Filter sessions')} placeholder={t('Filter sessions')} value={query} onChange={event => setQuery(event.target.value)} /></label>
        <label className="operations-check"><input type="checkbox" checked={waiting} onChange={event => setWaiting(event.target.checked)} />{t('Lock waits only')}</label>
        <button className="quiet-button operations-tail" disabled={busy || !id} onClick={() => setRevision(value => value + 1)}><RefreshCw size={15} />{t('Refresh activity')}</button>
      </div>
      {busy && <p className="operations-message" role="status"><LoaderCircle size={15} className="spin" />{t('Reading server activity…')}</p>}
      {error && <p className="notice-error operations-message" role="alert">{error}</p>}
      {report && <>
        <p className="operations-message activity-note" role="status">{report.sessions.length} {t('visible sessions')} · {report.sessions.filter(waitOnly).length} {t('lock waits')}
          {report.lockCoverage === 'activityOnly' && <> · {t('InnoDB lock details are unavailable for this connection.')}</>}
          {report.truncated && <> · {t('Showing the first 200 sessions.')}</>}
        </p>
        <div className="operations-body activity-body">
          <div className="activity-table">
            <table ref={table} aria-label={t('Server sessions')}>
              <thead><tr><th scope="col">ID</th><th scope="col">{t('User')}</th><th scope="col">{t('State')}</th><th scope="col">{t('Wait')}</th><th scope="col">{t('State age')}</th></tr></thead>
              <tbody>{rows.map((row, index) => <tr key={row.id} className={selected?.id === row.id ? 'operation-active' : undefined}>
                <td><button className="quiet-button" aria-label={`${t('Inspect session')} ${row.id}`} aria-pressed={row.id === selected?.id} tabIndex={row.id === selected?.id ? 0 : -1}
                  data-session={row.id} onClick={() => setFocused(row.id)} onKeyDown={event => {
                    if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return;
                    event.preventDefault();
                    const next = rows[index + (event.key === 'ArrowDown' ? 1 : -1)];
                    if (next) goto(next.id);
                  }}>{row.id}</button></td>
                <td>{row.user ?? '—'}</td><td>{row.state ?? '—'}</td>
                <td className={waitOnly(row) ? 'wait-lock' : undefined}>{row.waitType ?? '—'}</td><td>{age(row.stateSeconds)}</td>
              </tr>)}</tbody>
            </table>
            {!rows.length && <p className="operations-message">{t('No matching sessions.')}</p>}
          </div>
          <aside className="activity-detail" role="region" aria-label={t('Session details')}>
            {selected ? <><h3>{t('Session')} {selected.id}</h3>
              <dl>
                <dt>{t('State')}</dt><dd>{selected.state ?? '—'}</dd>
                <dt>{t('Wait event')}</dt><dd>{selected.waitEvent ?? '—'}</dd>
                <dt>{t('Transaction age')}</dt><dd>{age(selected.transactionSeconds)}</dd>
              </dl>
              <h4>{t('Blocking sessions')}</h4>
              {selected.blockers.length ? <ul>{selected.blockers.map(blocker => <li key={blocker}>
                {report.sessions.some(row => row.id === blocker)
                  ? <button className="quiet-button" aria-label={`${t('Go to session')} ${blocker}`} onClick={() => goto(blocker, true)}>{blocker}<ArrowUpRight size={14} /></button>
                  : <span>{blocker === '0' ? t('Prepared transaction') : `${blocker} · ${t('outside current view')}`}</span>}
              </li>)}</ul> : <p>{t('No blocker visible in this snapshot.')}</p>}
            </> : <p>{t('Select a session to see details.')}</p>}
          </aside>
        </div>
      </>}
    </div>
  </TableDialog>;
}
