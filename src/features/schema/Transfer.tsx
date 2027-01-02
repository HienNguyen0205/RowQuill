import { invoke } from '@tauri-apps/api/core';
import { useEffect, useMemo, useRef, useState } from 'react';
import { useMessage } from '../../app/strings';
import { listChildren } from '../../ipc/client';
import { errorMessage, type AppError, type ConnectionProfile, type ImportMapping, type ObjectRef, type RelationShape } from '../../ipc/contracts';
import { engineOf } from '../connections/connections';
import { objectKey, qualifiedName } from '../explorer/objectSearch';
import { TableDialog } from '../table/EditDiff';
import { ManagementSample, managementTable, type ManagementProps } from './Generator';
import { SchemaSelector } from './SchemaSelector';
import './schema.css';

type Preview = { token: string; columns: string[]; rows: (string | null)[][]; warningThreshold: number | null };
type Report = { status: 'running' | 'committed' | 'rolledBack' | 'cancelled' | 'unknown'; read: number; written: number; rejected: number; error?: AppError };

const statuses = {
  running: 'Transfer in progress', committed: 'Transfer committed', rolledBack: 'Transfer rolled back',
  cancelled: 'Transfer cancelled', unknown: 'Commit outcome unknown',
} as const;

function label(profile: ConnectionProfile | undefined, object: ObjectRef) {
  const engine = engineOf(profile);
  const endpoint = engine === 'sqlite' ? profile?.sqlitePath : profile && `${profile.host}:${profile.port}/${profile.database}`;
  return [profile?.label ?? object.database, endpoint, qualifiedName(object, engine)].filter(Boolean).join(' · ');
}

export function Transfer({ object, profiles, onClose }: ManagementProps) {
  const t = useMessage();
  const [scope, setScope] = useState<ObjectRef>();
  const [tables, setTables] = useState<ObjectRef[]>([]);
  const [name, setName] = useState('');
  const [source, setSource] = useState<RelationShape>();
  const [target, setTarget] = useState<RelationShape>();
  const [mapping, setMapping] = useState<ImportMapping[]>([]);
  const [preview, setPreview] = useState<Preview>();
  const [report, setReport] = useState<Report>();
  const [busy, setBusy] = useState<'preview' | 'run' | undefined>();
  const [cancelRequested, setCancelRequested] = useState(false);
  const inFlight = useRef(false);
  const [error, setError] = useState('');
  const [confirmed, setConfirmed] = useState(false);
  const eligible = useMemo(() => profiles.filter(item => !item.gridReadOnly && !item.sqliteReadOnly), [profiles]);
  const destination = tables.find(table => table.name === name);
  const sourceProfile = profiles.find(item => item.id === object.connectionId);
  const targetProfile = eligible.find(item => item.id === destination?.connectionId);
  const selected = mapping.filter(pair => pair.target !== '');
  const duplicate = new Set(selected.map(pair => pair.target)).size !== selected.length;

  useEffect(() => {
    let active = true;
    setSource(undefined);
    void managementTable(object).then(result => { if (active) setSource(result); })
      .catch(problem => { if (active) setError(errorMessage(problem)); });
    return () => { active = false; };
  }, [object]);

  useEffect(() => {
    setTables([]); setName(''); setTarget(undefined);
    if (!scope) return;
    let active = true;
    void listChildren(scope).then(page => {
      if (!active) return;
      const candidates = page.objects.filter(item => item.kind === 'table' && objectKey(item) !== objectKey(object));
      setTables(candidates); setName(candidates[0]?.name ?? '');
    }).catch(problem => { if (active) setError(errorMessage(problem)); });
    return () => { active = false; };
  }, [scope, object]);

  useEffect(() => {
    setTarget(undefined); setPreview(undefined); setConfirmed(false); setReport(undefined);
    if (!destination) return;
    let active = true;
    void managementTable(destination).then(result => { if (active) setTarget(result); })
      .catch(problem => { if (active) setError(errorMessage(problem)); });
    return () => { active = false; };
  }, [destination]);

  useEffect(() => {
    setMapping(source && target ? source.columns.map(column => ({ source: column.name, target: target.columns.some(candidate => candidate.name === column.name) ? column.name : '' })) : []);
  }, [source, target]);

  useEffect(() => {
    if (busy !== 'run') return;
    let active = true;
    const timer = window.setInterval(() => {
      void invoke<Report | null>('data_transfer_progress').then(progress => { if (active && progress) setReport(progress); }).catch(() => {});
    }, 400);
    return () => { active = false; window.clearInterval(timer); };
  }, [busy]);

  function reset() { setPreview(undefined); setReport(undefined); setConfirmed(false); setError(''); }

  async function perform(kind: 'preview' | 'run', action: () => Promise<void>) {
    if (inFlight.current) return;
    inFlight.current = true;
    setError(''); setBusy(kind);
    try { await action(); } catch (problem) { setError(errorMessage(problem)); }
    finally { inFlight.current = false; setBusy(undefined); }
  }

  return <TableDialog title="Data Transfer" description={label(sourceProfile, object)} onClose={onClose} busy={Boolean(busy)} className="schema-dialog data-dialog">
    <div className="data-tool-body">
      {error && <p className="notice-error" role="alert">{error}</p>}
      <div className="data-compare-picker">
        <SchemaSelector profiles={eligible} label="Destination" preferredId={eligible.find(item => item.id !== object.connectionId)?.id} onChange={setScope} initialFocus disabled={Boolean(busy)} />
        <label>{t('Destination table')}<select className="tool-input" disabled={Boolean(busy) || !tables.length} value={name} onChange={event => { reset(); setName(event.target.value); }}>
          {!tables.length && <option value="">{t('No other tables')}</option>}{tables.map(table => <option value={table.name} key={table.name}>{table.name}</option>)}
        </select></label>
      </div>
      {source && target && <fieldset disabled={Boolean(busy)} className="data-tool-body"><legend>{t('Column mapping')}</legend>
        <div className="data-mapping">{mapping.map((pair, index) => <label key={pair.source}>
          <span>{pair.source} <small>{source.columns[index].dataType}</small></span>
          <select className="tool-input" aria-label={`${t('Map column')} ${pair.source}`} value={pair.target} onChange={event => {
            reset(); setMapping(current => current.map(entry => entry === pair ? { ...entry, target: event.target.value } : entry));
          }}><option value="">{t('Skip')}</option>{target.columns.map(column => <option key={column.name} value={column.name}>{column.name} · {column.dataType}</option>)}</select>
        </label>)}</div>
        {duplicate && <p className="notice-error" role="alert">{t('Map each destination column only once.')}</p>}
        <div className="data-tool-actions"><button className="primary-button" disabled={duplicate || !selected.length} onClick={() => void perform('preview', async () => {
          reset();
          const request = { source: source.object, target: target.object, mapping: selected };
          setPreview(await invoke<Preview>('preview_data_transfer', { request }));
        })}>{t('Preview transfer')}</button></div>
      </fieldset>}
      {preview && target && <section className="data-tool-body" aria-label={t('Transfer preview')}>
        <p className="data-hint">{t('Destination')} · {label(targetProfile, target.object)}</p>
        <p className="data-hint">{t('First 20 source rows. Applying transfers the full table in one transaction, up to 100,000 rows and 128 MiB.')}</p>
        {preview.warningThreshold != null && <p className="data-hint">{t('The full transfer may exceed the destination’s affected-row warning threshold.')} {preview.warningThreshold} {t('rows')}</p>}
        {preview.rows.length ? <ManagementSample columns={preview.columns} rows={preview.rows} /> : <p>{t('The source table is empty.')}</p>}
        <label className="data-export-check"><input type="checkbox" checked={confirmed} disabled={Boolean(busy)} onChange={event => setConfirmed(event.target.checked)} />
          {t('I approve transferring the full source table with this column mapping.')}</label>
        <div className="data-tool-actions"><button className="primary-button" disabled={!confirmed || Boolean(busy)} onClick={() => void perform('run', async () => {
          const token = preview.token;
          setPreview(undefined); setCancelRequested(false);
          setReport({ status: 'running', read: 0, written: 0, rejected: 0 });
          try { setReport(await invoke<Report>('apply_data_transfer', { token, approveFullTransfer: confirmed })); }
          catch (problem) { setReport(undefined); throw problem; }
        })}>{t('Apply transfer transaction')}</button></div>
      </section>}
      {report && <section className="data-tool-body" aria-label={t('Transfer outcome')}>
        <p role="status">{t(statuses[report.status])} · {t('Read')} {report.read} · {t(report.status === 'running' ? 'Staged' : 'Written')} {report.status === 'unknown' ? '—' : report.written} · {t('Rejected')} {report.rejected}</p>
        {report.error && <p role="alert" className="notice-error">{errorMessage(report.error)}</p>}
      </section>}
      {busy === 'run' && <div className="data-tool-actions"><button className="quiet-button" disabled={cancelRequested} onClick={() => {
        setCancelRequested(true);
        void invoke('cancel_data_transfer').catch(problem => { setCancelRequested(false); setError(errorMessage(problem)); });
      }}>{t(cancelRequested ? 'Cancelling…' : 'Cancel transfer')}</button></div>}
    </div>
  </TableDialog>;
}
