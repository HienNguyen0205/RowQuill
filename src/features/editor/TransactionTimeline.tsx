import { useEffect, useState } from 'react';
import { useMessage } from '../../app/strings';
import type { TxEvent, TxKind } from '../../ipc/contracts';
import { sessionLabels } from './TransactionControls';

const eventLabels: Record<TxKind, string> = {
  begin: 'Begin transaction', statement: 'Statement', savepoint: 'Savepoint', release: 'Release savepoint',
  rollbackTo: 'Rollback to savepoint', commit: 'Commit', rollback: 'Rollback',
  implicitEnd: 'Implicit transaction end', disconnect: 'Session disconnected',
};

const outcomeLabels: Record<TxEvent['outcome'], string> = {
  succeeded: 'Succeeded', failed: 'Failed', cancelled: 'Cancelled', unknown: 'Unknown outcome',
};

export function TransactionTimeline({ events }: { events: TxEvent[] }) {
  const t = useMessage();
  const last = events.at(-1);
  const unconfirmedCommit = last?.kind === 'commit' && last.outcome === 'unknown';
  return <details className="transaction-timeline">
    <summary>{t('Transaction timeline')}{(events[0]?.sequence ?? 0) > 1 && <span className="transaction-badge">{t('Earlier events omitted')}</span>}</summary>
    <section aria-label={t('Transaction timeline')}>
      {unconfirmedCommit && <p className="notice-warning">{t('Verify the database before retrying the commit.')}</p>}
      {last?.status === 'unknown' && !unconfirmedCommit && <p className="notice-warning">{t('Verify the database before retrying this transaction.')}</p>}
      {!last ? <p>{t('No transaction events in this session.')}</p> : <ol>
        {events.map(event => <li key={event.sequence}>
          <strong>{t(eventLabels[event.kind])}</strong>
          <span>{t(outcomeLabels[event.outcome])}</span>
          <span>{t(sessionLabels[event.status])}</span>
          <time dateTime={`PT${event.elapsedMs / 1_000}S`}>{t('{duration} ms').replace('{duration}', String(event.elapsedMs))}</time>
        </li>)}
      </ol>}
    </section>
  </details>;
}

function duration(seconds: number) {
  const hours = Math.floor(seconds / 3_600);
  const minutes = Math.floor(seconds / 60) % 60;
  const remainder = String(seconds % 60).padStart(2, '0');
  return hours ? `${hours}:${String(minutes).padStart(2, '0')}:${remainder}` : `${minutes}:${remainder}`;
}

export function QueryCountdown({ atMs, seconds }: { atMs: number; seconds: number }) {
  const t = useMessage();
  const [left, setLeft] = useState(() => Math.max(0, Math.min(seconds, Math.ceil((atMs - performance.now()) / 1_000))));
  useEffect(() => {
    let timer: number | undefined;
    function count() {
      const ms = atMs - performance.now();
      setLeft(Math.max(0, Math.min(seconds, Math.ceil(ms / 1_000))));
      if (ms > 0) timer = window.setTimeout(count, (ms % 1_000 || 1_000));
    }
    count();
    return () => { if (timer !== undefined) window.clearTimeout(timer); };
  }, [atMs, seconds]);
  return <span className="query-countdown" role="timer" aria-label={t('Query time remaining')}
    title={t('Query time limit is {duration} seconds.').replace('{duration}', String(seconds))}>
    {t('{remaining} of {limit} left').replace('{remaining}', duration(left)).replace('{limit}', duration(seconds))}
  </span>;
}
