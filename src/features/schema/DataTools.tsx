import { Download, FileUp, GitCompareArrows, LoaderCircle } from 'lucide-react';
import { useEffect, useMemo, useState } from 'react';
import { useMessage } from '../../app/strings';
import * as ipc from '../../ipc/client';
import { errorMessage, type ConnectionProfile, type DataCell, type DataDiff, type ImportMapping, type ImportPreview, type ObjectRef } from '../../ipc/contracts';
import { engineOf } from '../connections/connections';
import { objectKey, qualifiedName } from '../explorer/objectSearch';
import { TableDialog } from '../table/EditDiff';
import { SchemaSelector } from './SchemaSelector';
import './schema.css';

export type DataMode = 'compare' | 'import' | 'export';
const titles = { compare: 'Compare table data', import: 'Import data', export: 'Export full table CSV' } as const;
const statuses = { added: 'Added', changed: 'Changed', removed: 'Removed', equal: 'Equal' } as const;

function cell(value: DataCell | undefined) {
  return value === undefined ? '—' : value.value === null ? 'NULL' : value.value === '' ? '""' : value.value;
}

export function DataTools({ mode, object, profiles, onClose, onBusy }: {
  mode: DataMode; object: ObjectRef; profiles: ConnectionProfile[]; onClose: () => void; onBusy: (value: boolean) => void;
}) {
  const t = useMessage();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [scope, setScope] = useState<ObjectRef>();
  const [tables, setTables] = useState<ObjectRef[]>([]);
  const [targetName, setTargetName] = useState('');
  const [loadingTables, setLoadingTables] = useState(false);
  const [diff, setDiff] = useState<DataDiff>();
  const [file, setFile] = useState<ImportPreview>();
  const [mapping, setMapping] = useState<ImportMapping[]>([]);
  const [neutralize, setNeutralize] = useState(true);
  const source = profiles.find(profile => profile.id === object.connectionId);
  const engine = engineOf(source);
  const eligible = useMemo(() => profiles.filter(profile => engineOf(profile) === engine), [engine, profiles]);
  const label = `${source?.label ?? object.database} · ${qualifiedName(object, engine)}`;
  const target = tables.find(table => table.name === targetName);
  const duplicate = new Set(mapping.filter(pair => pair.target).map(pair => pair.target)).size !== mapping.filter(pair => pair.target).length;
  const canImport = file && file.preview.rows > 0 && !file.preview.issues.length && mapping.some(pair => pair.target) && !duplicate;

  useEffect(() => {
    setTables([]); setTargetName(''); setDiff(undefined); setError('');
    if (!scope) { setLoadingTables(false); return; }
    let active = true;
    setLoadingTables(true);
    void ipc.listChildren(scope).then(page => {
      if (!active) return;
      const candidates = page.objects.filter(entry => entry.kind === 'table' && objectKey(entry) !== objectKey(object));
      setTables(candidates); setTargetName(candidates[0]?.name ?? '');
    }).catch(problem => { if (active) setError(errorMessage(problem)); })
      .finally(() => { if (active) setLoadingTables(false); });
    return () => { active = false; };
  }, [object, scope]);

  function close() {
    if (file) void ipc.discardTableImport(file.token).catch(() => {});
    onClose();
  }

  async function perform(action: () => Promise<void>) {
    setError(''); setNotice(''); setBusy(true); onBusy(true);
    try { await action(); }
    catch (problem) { setError(errorMessage(problem)); }
    finally { setBusy(false); onBusy(false); }
  }

  function chooseFile() {
    void perform(async () => {
      const value = await ipc.previewTableImport(object);
      if (!value) return;
      setFile(value);
      setMapping(value.preview.columns.map(column => ({ source: column, target: value.targets.includes(column) ? column : '' })));
    });
  }

  function apply() {
    if (!file || !canImport) return;
    void perform(async () => {
      setFile(undefined);
      const report = await ipc.applyTableImport(file.token, mapping.filter(pair => pair.target));
      setNotice(`${report.inserted} ${t('rows imported')}`);
    });
  }

  return <TableDialog title={titles[mode]} description={label} onClose={close} busy={busy} className="schema-dialog data-dialog">
    {error && <p className="notice-error tool-status" role="alert">{error}</p>}
    {notice && <p className="tool-status" role="status">{notice}</p>}
    {busy && <p className="tool-status" role="status"><LoaderCircle size={15} className="spin" /> {t('Working…')}</p>}
    {mode === 'compare' && <div className="data-tool-body">
      <p className="data-hint">{t('Compare matching primary keys and columns on up to 2,000 rows per table.')}</p>
      <fieldset className="data-compare-picker" disabled={busy}>
        <SchemaSelector profiles={eligible} label="Target" preferredId={eligible.find(item => item.id !== source?.id)?.id ?? source?.id} onChange={setScope} />
        <label>{t('Target table')}<select className="tool-input" aria-label={t('Target table')} disabled={loadingTables || !tables.length} value={targetName}
          onChange={event => { setTargetName(event.target.value); setDiff(undefined); }}>
          {!tables.length && <option value="">{t(loadingTables ? 'Loading tables…' : 'No other tables')}</option>}
          {tables.map(entry => <option key={entry.name} value={entry.name}>{entry.name}</option>)}
        </select></label>
        <button className="primary-button" disabled={!target} onClick={() => {
          if (target) void perform(async () => { setDiff(undefined); setDiff(await ipc.compareTableData(object, target)); });
        }}><GitCompareArrows size={15} /> {t('Compare')}</button>
      </fieldset>
      {diff && <DataDifferences diff={diff} />}
    </div>}
    {mode === 'import' && <div className="data-tool-body">
      <div className="data-tool-actions"><button data-autofocus className="primary-button" disabled={busy} onClick={chooseFile}><FileUp size={16} /> {t('Choose CSV or JSON')}</button>
        <span>{file ? `${file.fileName} · ${file.preview.rows} ${t('rows ready for preview')}` : t('CSV header or flat JSON array · up to 8 MiB and 2,000 rows')}</span></div>
      {file && <>
        {file.preview.issues.length > 0 && <ul className="data-errors" aria-label={t('Import errors')}>{file.preview.issues.map(entry => <li key={entry.line}>{t('Input row')} {entry.line} · {entry.message}</li>)}</ul>}
        <div className="data-import-grid">
          <section><h3>{t('Column mapping')}</h3><div className="data-mapping">{mapping.map((pair, index) => <label key={pair.source}>
            <span title={pair.source}>{pair.source}</span><select className="tool-input" aria-label={`${t('Map column')} ${pair.source}`} disabled={busy} value={pair.target}
              onChange={event => setMapping(current => current.map((entry, position) => position === index ? { ...entry, target: event.target.value } : entry))}>
              <option value="">{t('Skip')}</option>{file.targets.map(column => <option value={column} key={column}>{column}</option>)}
            </select></label>)}</div>
          </section>
          <section><h3>{t('File preview')}</h3><div className="data-table-scroll" tabIndex={0}>
            <table className="tool-table"><thead><tr>{file.preview.columns.map(column => <th key={column} scope="col">{column}</th>)}</tr></thead>
              <tbody>{file.preview.sample.map((row, index) => <tr key={index}>{row.map((value, field) => <td key={field}>{cell({ value })}</td>)}</tr>)}</tbody>
            </table></div>
          </section>
        </div>
        {duplicate && <p className="notice-error" role="alert">{t('Map each destination column only once.')}</p>}
        <div className="data-tool-actions"><button className="primary-button" disabled={busy || !canImport} onClick={apply}>{t('Apply import transaction')}</button>
          <span>{t('Unmapped destination columns use their database defaults.')}</span></div>
      </>}
    </div>}
    {mode === 'export' && <div className="data-tool-body">
      <p className="data-hint">{t('Export every row this connection can read, including rows beyond the table grid.')}</p>
      <label className="data-export-check"><input type="checkbox" checked={neutralize} disabled={busy} onChange={event => setNeutralize(event.target.checked)} />{t('Neutralize spreadsheet formulas')}</label>
      <div className="data-tool-actions"><button className="primary-button" data-autofocus disabled={busy} onClick={() => void perform(async () => {
        const report = await ipc.exportTableCsv(object, neutralize);
        if (report) setNotice(`${report.rows} ${t('rows exported')}`);
      })}><Download size={15} /> {t('Choose CSV destination')}</button>
        {busy && <button className="quiet-button" onClick={() => void ipc.cancelTableExport().catch(problem => setError(errorMessage(problem)))}>{t('Cancel export')}</button>}</div>
    </div>}
  </TableDialog>;
}

function DataDifferences({ diff }: { diff: DataDiff }) {
  const t = useMessage();
  return <section className="data-diff-results">
    <div className="data-diff-summary" role="status">{Object.entries(statuses).map(([key, label]) => <span className={`diff-state ${key}`} key={key}>{diff[key as keyof typeof statuses]} {t(label)}</span>)}</div>
    {diff.added + diff.changed + diff.removed > diff.changes.length && <p className="data-hint">{t('Showing the first 100 changed rows.')}</p>}
    <div className="schema-changes" aria-label={t('Data differences')}>
      {diff.changes.map((change, index) => <details key={index}><summary><span className={`diff-state ${change.kind}`}>{t(statuses[change.kind])}</span>
        <strong>{change.key.map((value, key) => `${diff.primaryKey[key]} = ${cell(value)}`).join(' · ')}</strong></summary>
        <div className="data-table-scroll" tabIndex={0}><table className="tool-table"><thead><tr><th>{t('Column')}</th><th>{t('Target now')}</th><th>{t('Source desired')}</th></tr></thead>
          <tbody>{diff.columns.map((column, field) => <tr key={column}><th scope="row">{column}</th>
            <td title={change.before?.[field].storage}>{cell(change.before?.[field])}</td><td title={change.after?.[field].storage}>{cell(change.after?.[field])}</td>
          </tr>)}</tbody></table></div>
      </details>)}
      {!diff.changes.length && <p className="tools-empty">{t('No data differences.')}</p>}
    </div>
  </section>;
}
