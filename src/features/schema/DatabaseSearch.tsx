import { Search } from 'lucide-react';
import { useEffect, useState } from 'react';
import { useMessage } from '../../app/strings';
import { loadSchema } from '../../ipc/client';
import { errorMessage, type ConnectionProfile, type ObjectRef, type SchemaSnapshot, type TableBrowseRequest } from '../../ipc/contracts';
import { cancelSearch, prepareSearch, runSearch, type SearchMatch, type SearchPreview, type SearchProgress, type SearchReport, type SearchResult } from '../../ipc/management';
import { TableDialog } from '../table/EditDiff';
import { SchemaSelector } from './SchemaSelector';

// The backend sends one character more than is shown for a shortened value.
const shownCharacters = 512;
const shortened = (cell: string) => [...cell].length > shownCharacters;
const shown = (cell: string | null) => cell === null ? 'NULL' : shortened(cell) ? `${[...cell].slice(0, shownCharacters).join('')}…` : cell;

export function DatabaseSearch({ profiles, activeId, onClose, onOpen }: {
  profiles: ConnectionProfile[]; activeId?: string; onClose: () => void;
  onOpen: (object: ObjectRef, filters?: TableBrowseRequest['filters']) => void;
}) {
  const t = useMessage();
  const [scope, setScope] = useState<ObjectRef>();
  const [catalog, setCatalog] = useState<SchemaSnapshot>();
  const [tables, setTables] = useState<Record<string, string[]>>({});
  const [kind, setKind] = useState<SearchMatch['kind']>('exact');
  const [value, setValue] = useState('');
  const [busy, setBusy] = useState<'load' | 'review' | 'run'>();
  const [warning, setWarning] = useState('');
  const [preview, setPreview] = useState<SearchPreview>();
  const [report, setReport] = useState<SearchReport>();
  const [progress, setProgress] = useState<SearchProgress>();
  const chosen = Object.entries(tables).filter(([, columns]) => columns.length);
  const filter: SearchMatch = kind === 'null' ? { kind } : { kind, value };
  const profile = profiles.find(item => item.id === scope?.connectionId);

  useEffect(() => {
    setTables({}); setCatalog(undefined); setPreview(undefined); setReport(undefined); setWarning('');
    if (!scope) { setBusy(undefined); return; }
    let live = true;
    setBusy('load');
    void loadSchema(scope).then(snapshot => { if (live) setCatalog(snapshot); })
      .catch(error => { if (live) setWarning(errorMessage(error)); })
      .finally(() => { if (live) setBusy(undefined); });
    return () => { live = false; };
  }, [scope]);

  async function review() {
    if (!scope || busy || !chosen.length) return;
    setWarning(''); setReport(undefined); setBusy('review');
    try { setPreview(await prepareSearch({ scope, tables: chosen.map(([name, columns]) => ({ name, columns })), filter })); }
    catch (error) { setWarning(errorMessage(error)); }
    finally { setBusy(undefined); }
  }

  async function run() {
    if (!preview || busy) return;
    setWarning(''); setBusy('run'); setProgress({ completed: 0, total: preview.tables });
    try { setReport(await runSearch(preview.id, setProgress)); }
    catch (error) { setWarning(errorMessage(error)); }
    finally { setPreview(undefined); setBusy(undefined); }
  }

  function open(result: SearchResult, cells: (string | null)[]) {
    const { step } = result;
    const columns = [...step.columns, ...step.primaryKey.filter(name => !step.columns.includes(name))];
    const keys = step.primaryKey.map(column => ({ column, value: cells[columns.indexOf(column)] }));
    if (keys.length && keys.every(key => key.value != null && !shortened(key.value))) { onOpen(step.object, keys); return; }
    const match = step.columns.findIndex((_, index) => kind === 'null' ? cells[index] === null
      : typeof cells[index] === 'string' && (kind === 'exact' ? cells[index] === value : cells[index]!.includes(value)));
    onOpen(step.object, match >= 0 && !shortened(cells[match] ?? '') ? [{ column: step.columns[match], value: cells[match] }] : undefined);
  }

  function invalidate() { setPreview(undefined); setReport(undefined); }
  return <TableDialog title="Database search" className="management-dialog" icon={<Search size={18} />} busy={busy === 'run'} onClose={onClose}>
    <div className="table-dialog-content management-content">
      <SchemaSelector profiles={profiles} preferredId={activeId} label="Search scope" onChange={setScope} initialFocus disabled={busy === 'run' || busy === 'review'} />
      <fieldset className="connection-fields" disabled={!!busy}>
        <label>{t('Match type')}<select value={kind} onChange={event => { invalidate(); setKind(event.target.value as SearchMatch['kind']); }}>
          <option value="exact">{t('Equals')}</option><option value="contains">{t('Contains')}</option><option value="null">{t('Is NULL')}</option>
        </select></label>
        {kind !== 'null' && <label>{t('Search value')}<input maxLength={4096} value={value} onChange={event => { invalidate(); setValue(event.target.value); }} /></label>}
      </fieldset>
      <div className="management-table-list">{catalog?.relations.filter(table => table.plainTable).map(({ object, columns }) => {
        const selected = Object.hasOwn(tables, object.name);
        const current = tables[object.name] ?? [];
        return <details key={object.name} open={selected || undefined}>
          <summary>{object.name} · {current.length}</summary>
          <fieldset disabled={!!busy}>
            {columns.filter(column => !/blob|bytea|binary|geometry|bit\(|xml|json|array/i.test(column.dataType)).map(column =>
              <label className="check-field" key={column.name}>
                <input type="checkbox" checked={current.includes(column.name)}
                  disabled={!current.includes(column.name) && (current.length >= 20 || !selected && chosen.length >= 50)}
                  onChange={event => {
                    const updated = event.target.checked ? [...current, column.name] : current.filter(name => name !== column.name);
                    setTables(previous => {
                      const next = { ...previous };
                      if (updated.length) Object.defineProperty(next, object.name, { value: updated, writable: true, configurable: true, enumerable: true });
                      else delete next[object.name];
                      return next;
                    });
                    invalidate();
                  }} />{column.name}
              </label>)}
          </fieldset>
        </details>;
      })}</div>
      {preview && <p role="status">{profile?.label} · {preview.tables} {t('tables')} · {preview.columns} {t('columns')}
        {preview.production && <> · {t('Production')}</>}</p>}
      {progress && busy === 'run' && <progress aria-label={t('Search progress')} max={progress.total} value={progress.completed} />}
      {warning && <p className="notice-error" role="alert">{t(warning)}</p>}
      {report?.results.map(result => <article key={result.step.object.name} className="management-result">
        <h3>{result.step.object.name} · {result.lowerBound ? '≥ ' : ''}{result.count}</h3>
        {!!result.rows.length && <div className="management-result-table"><table>
          <thead><tr>{result.step.columns.map(name => <th key={name}>{name}</th>)}<th>{t('Open')}</th></tr></thead>
          <tbody>{result.rows.map((row, index) => <tr key={index}>
            {row.slice(0, result.step.columns.length).map((cell, column) => <td key={column}>{shown(cell)}</td>)}
            <td><button type="button" className="quiet-button" onClick={() => open(result, row)}>{t(result.step.primaryKey.length ? 'Open matching row' : 'Open filtered table')}</button></td>
          </tr>)}</tbody>
        </table></div>}
      </article>)}
      {report?.errors.map(item => <p role="alert" key={item.object.name}>{item.object.name} · {errorMessage(item.error)}</p>)}
      {!!report?.pending.length && <p role="status">{t('Tables not searched')} · {report.pending.map(item => item.name).join(', ')}</p>}
    </div>
    <footer className="dialog-footer"><div /><div>
      {busy === 'run' ? <button type="button" className="quiet-button" onClick={() => void cancelSearch().catch(error => setWarning(errorMessage(error)))}>{t('Cancel search')}</button>
        : <button type="button" className="quiet-button" onClick={onClose}>{t('Close')}</button>}
      {preview ? <button type="button" className="primary-button" disabled={!!busy} onClick={() => void run()}>{t('Run reviewed search')}</button>
        : <button type="button" className="primary-button" disabled={!!busy || !chosen.length} onClick={() => void review()}>{t('Review search scope')}</button>}
    </div></footer>
  </TableDialog>;
}
