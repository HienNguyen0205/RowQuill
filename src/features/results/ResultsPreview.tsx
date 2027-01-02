import { Braces, CircleAlert, CircleCheck, Grid2X2, LoaderCircle, MessageSquareText, Terminal, Workflow } from 'lucide-react';
import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import type { ResultSnapshot } from './compareResults';
import { ResultComparisonView } from './ResultComparisonView';
import './comparison.css';
import { errorMessage, type Engine, type ExplainPlan, type NewPlan, type ViewRuleScope, type WorkbookSheet } from '../../ipc/contracts';
import { useMessage } from '../../app/strings';
import { ExplainPanel } from '../explain/ExplainPanel';
import type { OpenIndexDraft } from '../explain/IndexAdvicePanel';
import type { ResultState } from './results';

import { ResultGrid } from './ResultGrid';
import type { Density } from './gridModel';
import { queryRowIds, type QueryGridView } from './columnFilters';
import type { WidgetView } from '../operations/dashboard';

type View = 'rows' | 'messages' | 'plan' | 'pinned' | 'compare';

export function ResultsPreview({ result, source, pinned, onPin, onPinDashboard, comparing, onComparing, runId, plan, planSource, editorSql, onIndexDraft, runShortcut, entrances, welcome, engine, density = 'normal', onDensity = () => {}, formatScope }: {
  result: ResultState;
  source?: string;
  pinned?: ResultSnapshot;
  onPin?: (snapshot?: ResultSnapshot) => void;
  onPinDashboard?: (view: WidgetView) => void;
  /** Whether the previous run of this console was being compared. Each run mounts a new preview. */
  comparing?: boolean;
  onComparing?: (comparing: boolean) => void;
  runId?: string;
  plan?: ExplainPlan;
  planSource?: Omit<NewPlan, 'plan'>;
  editorSql?: string;
  onIndexDraft?: OpenIndexDraft;
  runShortcut?: string;
  entrances?: Map<string, number>;
  welcome?: ReactNode;
  engine?: Engine;
  density?: Density;
  onDensity?: (density: Density) => void;
  formatScope?: Omit<ViewRuleScope, 'columns'>;
}) {
  const t = useMessage();
  const [chosen, setView] = useState<View>(plan ? 'plan' : comparing && pinned ? 'compare' : 'rows');
  const [index, setIndex] = useState(0);
  const gridViews = useRef(new Map<number, QueryGridView>());
  useEffect(() => { if (plan) setView('plan'); }, [plan]);
  useEffect(() => {
    if (!pinned && (chosen === 'pinned' || chosen === 'compare')) setView('rows');
  }, [pinned, chosen]);
  function choose(next: View) {
    setView(next);
    onComparing?.(next === 'compare');
  }
  const current = result.sets?.[index] ?? result;
  const partial = !!result.truncated || ['cancelled', 'failed', 'disconnected'].includes(result.status);
  const snapshot = useMemo<ResultSnapshot>(() => ({
    columns: current.columns, rows: current.rows, binary: current.binary, masked: current.masked, source,
    truncated: partial, pinnedAt: 0,
    shortenedBinary: current.binary?.some(([row, column]) => current.rows[row]?.[column]?.includes('…')),
  }), [current.columns, current.rows, current.binary, current.masked, partial, source]);
  const working = result.status === 'running' || result.status === 'cancelling';
  const comparable = !working && current.columns.length > 0;
  const view = chosen === 'compare' && !comparable ? 'rows' : chosen;
  const showingPin = view === 'pinned' && pinned;
  const displayedSource = showingPin ? showingPin.source : source;
  const messagesAvailable = result.messages.length > 0 || !!result.error;
  function otherWorkbookSheets(): WorkbookSheet[] {
    return Object.entries(result.sets ?? {}).flatMap(([key, set]) => {
      const resultIndex = Number(key);
      if (resultIndex === index || !set.columns.length) return [];
      const view = gridViews.current.get(resultIndex);
      const columnIds = set.columns.flatMap((_, column) => view?.hidden.includes(column) ? [] : [column]);
      const maskedColumns = new Set(set.masked?.map(([, column]) => column));
      const maskedCells = new Set(set.masked?.map(([row, column]) => `${row}:${column}`));
      const binaryCells = new Set(set.binary?.map(([row, column]) => `${row}:${column}`));
      const rowIds = queryRowIds(set.rows, view?.filter ?? '', view?.sort, columnIds, maskedColumns, (row, column) => {
        const coordinate = `${row}:${column}`;
        return maskedCells.has(coordinate) ? { kind: 'masked' } : binaryCells.has(coordinate) ? { kind: 'binary' } : set.rows[row]?.[column] ?? null;
      }, view?.columnRules ?? {});
      return [{ resultIndex, name: t('Result {number}').replace('{number}', String(resultIndex + 1)), rowIds, columnIds }];
    });
  }
  return <div className="results-view">
    <div className="results-bar">
      <div className="result-switch" role="group" aria-label={t('Result view')}>
        <button className={view === 'rows' ? 'selected' : ''} aria-pressed={view === 'rows'} onClick={() => choose('rows')}><Grid2X2 size={14} /> {t('Results')}</button>
        <button className={view === 'messages' ? 'selected' : ''} aria-pressed={view === 'messages'} onClick={() => choose('messages')}><MessageSquareText size={14} /> {t('Messages')}{messagesAvailable && <span className="message-dot" />}</button>
        {plan && <button className={view === 'plan' ? 'selected' : ''} aria-pressed={view === 'plan'} onClick={() => choose('plan')}><Workflow size={14} /> {t('Plan')}</button>}
        {pinned && <>
          <button className={view === 'pinned' ? 'selected' : ''} aria-pressed={view === 'pinned'} onClick={() => choose('pinned')}>
            {t('Pinned')} {new Date(pinned.pinnedAt).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}
          </button>
          <button className={view === 'compare' ? 'selected' : ''} aria-pressed={view === 'compare'} disabled={!comparable} onClick={() => choose('compare')}>{t('Compare')}</button>
          <button onClick={() => onPin?.(undefined)}>{t('Unpin result')}</button>
        </>}
        {onPin && view === 'rows' && <button disabled={!comparable} onClick={() => onPin({ ...snapshot, pinnedAt: Date.now() })}>{t('Pin result')}</button>}
        {view === 'rows' && result.sets && Object.keys(result.sets).length > 1 && <select className="result-set-picker" aria-label={t('Statement result')} value={index} onChange={event => setIndex(Number(event.target.value))}>
          {Object.keys(result.sets).map(key => <option key={key} value={key}>{t('Result {number}').replace('{number}', String(Number(key) + 1))}</option>)}
        </select>}
      </div>
      <div className="result-meta">{working && (view !== 'rows' || current.columns.length > 0) && <span className="query-progress" role="status"><LoaderCircle size={13} className="spin" aria-hidden="true" />{t(result.status === 'cancelling' ? 'Cancelling query' : 'Running query')}</span>}{displayedSource && <span className="result-source" title={displayedSource}>{displayedSource}</span>}{(showingPin ? showingPin.truncated : result.truncated) && <span title={t('Only the retained preview rows are shown')} className="notice-warning">{t('Truncated')}</span>}{!showingPin && result.elapsedMs !== undefined && <span>{result.elapsedMs.toLocaleString()} ms</span>}</div>
    </div>
    {result.error && <div role="alert" className="result-alert"><CircleAlert size={15} /><span>{errorMessage(result.error)}</span>{result.error.details && <small>{result.error.details}</small>}</div>}
    {!result.error && (result.status === 'failed' || result.status === 'disconnected') && current.columns.length > 0 &&
      <div role="alert" className="result-alert"><CircleAlert size={15} />{t(result.status === 'failed' ? 'Query failed' : 'Session disconnected')}</div>}
    {current.columns.length > 0 && result.status === 'cancelled' && !result.error &&
      <div role="status" className="result-warning"><CircleAlert size={15} /> {t('Query cancelled')}</div>}
    {result.truncated && result.status === 'running' &&
      <div role="status" className="result-warning"><CircleAlert size={15} /> {t('The preview limit is reached. The query is still running; cancel it if you do not need the remaining rows.')}</div>}
    {result.sessionClosed && <div className="result-warning"><CircleAlert size={15} /> {t('Session closed. The next run will open a new session.')}</div>}
    {view === 'pinned' && pinned ? <ResultGrid key="pinned" columns={pinned.columns} rows={pinned.rows} binary={pinned.binary} masked={pinned.masked} running={false} truncated={pinned.truncated} density={density} onDensity={onDensity} insertDefaults={{ engine }} />
      : view === 'compare' && pinned ? <ResultComparisonView key={pinned.pinnedAt} before={pinned} after={snapshot} />
      : view === 'plan' && plan ? <ExplainPanel plan={plan} source={planSource} editorSql={editorSql} onIndexDraft={onIndexDraft} /> : view === 'messages' ? <div className="messages-view" tabIndex={0}>
      {result.error && <p className="notice-error">{errorMessage(result.error)}</p>}
      {result.messages.map((message, index) => <p key={index}>{message}</p>)}
      {!messagesAvailable && <p>{t('No database messages.')}</p>}
    </div> : current.columns.length > 0 ? <ResultGrid key={index} entrances={entrances} rows={current.rows} binary={current.binary} masked={current.masked} columns={current.columns} runId={runId} resultIndex={index} firstBatchSentAt={current.firstBatchSentAt} truncated={partial} running={working} density={density} onDensity={onDensity} insertDefaults={{ engine }}
      initialView={gridViews.current.get(index)} onViewChange={view => gridViews.current.set(index, view)} otherWorkbookSheets={otherWorkbookSheets}
      formatScope={formatScope && { ...formatScope, source: `${formatScope.source}:${index}` }}
      onPinDashboard={index === 0 && result.status === 'succeeded' ? onPinDashboard : undefined} /> : result.status === 'idle' && welcome ? welcome : <div className="results-empty" role="status">
      {working ? <><span className="section-icon"><LoaderCircle size={22} className="spin" /></span><strong>{t(result.status === 'cancelling' ? 'Cancelling query' : 'Running query')}</strong><span>{t('Waiting for the database')}</span></> :
        result.status === 'succeeded' ? <><span className="section-icon"><CircleCheck size={22} /></span><strong>{t('Statement completed')}</strong><span>{current.affectedRows ?? '0'} {t('affected rows')}</span></> :
          result.status === 'failed' || result.status === 'disconnected' || result.status === 'cancelled' ? <><span className="section-icon"><Terminal size={21} /></span><strong>{t(result.status === 'cancelled' && !result.error ? 'Query cancelled' : result.status === 'disconnected' ? 'Session disconnected' : 'Query failed')}</strong><span>{t('SQL is still available in the editor.')}</span></> :
            <><span className="section-icon"><Braces size={22} /></span><strong>{t('Query results appear here')}</strong>{runShortcut && <span>{t('Run the current statement with')} <kbd>{runShortcut}</kbd></span>}</>}
    </div>}
  </div>;
}
