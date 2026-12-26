import { Braces, ChevronLeft, ChevronRight, CircleAlert, CircleCheck, Grid2X2, LoaderCircle, MessageSquareText, Terminal } from 'lucide-react';
import { useState } from 'react';
import type { ResultState } from './results';

const pageSize = 200;

export function ResultsPreview({ result, source }: { result: ResultState; source?: string }) {
  const [view, setView] = useState<'rows' | 'messages'>('rows');
  const [page, setPage] = useState(0);
  const pages = Math.max(1, Math.ceil(result.rows.length / pageSize));
  const current = Math.min(page, pages - 1);
  const first = current * pageSize;
  const rows = result.rows.slice(first, first + pageSize);
  const working = result.status === 'running' || result.status === 'cancelling';
  const messagesAvailable = result.messages.length > 0 || !!result.error;
  return <div className="results-view">
    <div className="results-bar">
      <div className="result-switch" role="group" aria-label="Result view">
        <button className={view === 'rows' ? 'selected' : ''} aria-pressed={view === 'rows'} onClick={() => setView('rows')}><Grid2X2 size={14} /> Results</button>
        <button className={view === 'messages' ? 'selected' : ''} aria-pressed={view === 'messages'} onClick={() => setView('messages')}><MessageSquareText size={14} /> Messages{messagesAvailable && <span className="message-dot" />}</button>
      </div>
      <div className="result-meta">{source && <span className="result-source">{source}</span>}{result.truncated && <span title="Only the retained preview rows are shown" className="notice-warning">Truncated</span>}{result.elapsedMs !== undefined && <span>{result.elapsedMs.toLocaleString()} ms</span>}</div>
    </div>
    {result.error && <div role="alert" className="result-alert"><CircleAlert size={15} /><span>{result.error.message}</span>{result.error.details && <small>{result.error.details}</small>}</div>}
    {result.sessionClosed && <div className="result-warning"><CircleAlert size={15} /> Session closed. The next run will open a new session.</div>}
    {view === 'messages' ? <div className="messages-view" tabIndex={0}>
      {result.error && <p className="notice-error">{result.error.message}</p>}
      {result.messages.map((message, index) => <p key={index}>{message}</p>)}
      {!messagesAvailable && <p>No database messages.</p>}
    </div> : result.columns.length > 0 ? <>
      <div className="table-scroll" tabIndex={0} aria-label="Result rows">
        <table><thead><tr><th scope="col" aria-label="Row number">#</th>{result.columns.map((column, index) => <th key={index} scope="col">{column}</th>)}</tr></thead>
          <tbody>{rows.map((row, index) => <tr key={first + index}><th scope="row">{first + index + 1}</th>{row.map((cell, column) => <td key={column} title={cell?.slice(0, 500)} className={cell === null ? 'null-cell' : /^-?\d+(\.\d+)?$/.test(cell) ? 'numeric-cell' : ''}>
            {cell === null ? 'NULL' : cell === '' ? <span className="empty-cell" title="Empty string">''</span> : cell.length > 1800 ? `${cell.slice(0, 1800)}…` : cell}
          </td>)}</tr>)}</tbody></table>
        {!rows.length && !working && <p className="table-no-rows">No rows returned.</p>}
      </div>
      <div className="grid-footer"><span>{result.rows.length.toLocaleString()} {result.rows.length === 1 ? 'row' : 'rows'} {result.truncated ? 'shown' : working ? 'received' : ''}</span><div>
        {pages > 1 && <><button className="icon-button" aria-label="Previous results page" disabled={current === 0} onClick={() => setPage(current - 1)}><ChevronLeft size={15} /></button><span>{first + 1}–{Math.min(first + pageSize, result.rows.length)}</span><button className="icon-button" aria-label="Next results page" disabled={current >= pages - 1} onClick={() => setPage(current + 1)}><ChevronRight size={15} /></button></>}
      </div></div>
    </> : <div className="results-empty" role="status">
      {working ? <><span className="section-icon"><LoaderCircle size={22} className="spin" /></span><strong>{result.status === 'cancelling' ? 'Cancelling query' : 'Running query'}</strong><span>Waiting for PostgreSQL</span></> :
        result.status === 'succeeded' ? <><span className="section-icon"><CircleCheck size={22} /></span><strong>Statement completed</strong><span>{result.affectedRows ?? '0'} affected rows</span></> :
          result.status === 'failed' || result.status === 'disconnected' || result.status === 'cancelled' ? <><span className="section-icon"><Terminal size={21} /></span><strong>{result.status === 'cancelled' ? 'Query cancelled' : result.status === 'disconnected' ? 'Session disconnected' : 'Query failed'}</strong><span>SQL is still available in the editor.</span></> :
            <><span className="section-icon"><Braces size={22} /></span><strong>Query results appear here</strong><span>Run the current statement with <kbd>Ctrl Enter</kbd></span></>}
    </div>}
  </div>;
}
