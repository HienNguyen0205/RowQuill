import { invoke } from '@tauri-apps/api/core';
import { useEffect, useRef, useState } from 'react';
import { useMessage } from '../../app/strings';
import { listChildren } from '../../ipc/client';
import { errorMessage, type ColumnShape, type ConnectionProfile, type ImportReport, type ObjectRef, type RelationShape } from '../../ipc/contracts';
import { engineOf } from '../connections/connections';
import { objectKey, qualifiedName } from '../explorer/objectSearch';
import { TableDialog } from '../table/EditDiff';
import './schema.css';

export type ManagementProps = { object: ObjectRef; profiles: ConnectionProfile[]; onClose: () => void };

type Rule = { kind: 'integer'; minimum: string; maximum: string } | { kind: 'text'; prefix: string }
  | { kind: 'date'; first: string; days: number } | { kind: 'uuid' } | { kind: 'null' } | { kind: 'foreignKey' };
type RuleKind = Rule['kind'] | 'skip';
type ColumnRule = { column: string; rule: Rule; unique: boolean; nullPercent: number };
type Settings = { relation: RelationShape; rows: number; columns: ColumnRule[] };
type Sample = { object: ObjectRef; columns: string[]; rows: number; sample: (string | null)[][] };
type Preview = { token: string; seed: string; version: number; tables: Sample[]; warningThreshold: number | null };

export const managementTable = (object: ObjectRef, full = false) => invoke<RelationShape>('data_management_table', { object, full });

export function ManagementSample({ columns, rows }: { columns: string[]; rows: (string | null)[][] }) {
  return <div className="data-table-scroll" tabIndex={0}><table className="tool-table">
    <thead><tr>{columns.map(column => <th key={column} scope="col">{column}</th>)}</tr></thead>
    <tbody>{rows.map((row, index) => <tr key={index}>{row.map((value, field) => <td key={field}>{value === null ? 'NULL' : value === '' ? '""' : value}</td>)}</tr>)}</tbody>
  </table></div>;
}

const kinds = { skip: 'Default / skip', integer: 'Integer', text: 'Text', date: 'Date', uuid: 'UUID', null: 'NULL', foreignKey: 'Generated parent key' } as const;

function defaultRule(kind: Rule['kind'], boolean = false): Rule {
  if (kind === 'integer') return { kind, minimum: boolean ? '0' : '1', maximum: boolean ? '1' : '100' };
  if (kind === 'text') return { kind, prefix: 'sample-' };
  if (kind === 'date') return { kind, first: '2026-01-01', days: 365 };
  return { kind };
}

function writable(column: ColumnShape) {
  const special = column.special?.toLowerCase() ?? '';
  return !special.includes('generated') && !special.includes('hidden') && !special.includes('identity=a');
}

const isBoolean = (type: string) => /^(bool|tinyint\(1\))/u.test(type);

function settings(relation: RelationShape): Settings {
  const columns: ColumnRule[] = [];
  for (const column of relation.columns) {
    if (!writable(column)) continue;
    const key = relation.primaryKey.includes(column.name);
    const foreign = relation.foreignKeys.some(reference => reference.columns.includes(column.name));
    const type = column.dataType.toLowerCase();
    if (!foreign && (column.defaultValue !== null || column.special?.includes('auto_increment'))) continue;
    const kind: RuleKind = foreign ? 'foreignKey' : /^(tinyint|smallint|mediumint|integer|int|bigint|numeric|decimal|real|double|float|bool)/u.test(type) ? 'integer'
      : type === 'uuid' ? 'uuid' : /^(date|timestamp)/u.test(type) ? 'date' : /char|clob|text/u.test(type) ? 'text' : 'skip';
    if (kind !== 'skip') columns.push({ column: column.name, rule: defaultRule(kind, isBoolean(type)), unique: key && relation.primaryKey.length === 1, nullPercent: 0 });
  }
  return { relation, rows: 10, columns };
}

export function Generator({ object, profiles, onClose }: ManagementProps) {
  const t = useMessage();
  const [seed, setSeed] = useState('42');
  const [chosen, setChosen] = useState<Settings[]>([]);
  const [candidates, setCandidates] = useState<ObjectRef[]>([]);
  const [candidate, setCandidate] = useState('');
  const [preview, setPreview] = useState<Preview>();
  const [completed, setCompleted] = useState(0);
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const profile = profiles.find(item => item.id === object.connectionId);
  const engine = engineOf(profile);
  const next = preview?.tables[completed];
  const available = candidates.filter(table => !chosen.some(entry => objectKey(entry.relation.object) === objectKey(table)));
  const production = profile?.environment === 'production';
  const readOnly = profile?.gridReadOnly || profile?.sqliteReadOnly;
  const rowCount = chosen.reduce((total, entry) => total + entry.rows, 0);

  useEffect(() => {
    let live = true;
    setChosen([]);
    setCandidates([]);
    setPreview(undefined);
    if (!object.schema) return;
    const scope: ObjectRef = { ...object, name: object.schema, kind: 'schema', relation: null, dataType: null };
    void managementTable(object, true).then(relation => { if (live) setChosen([settings(relation)]); })
      .catch(problem => { if (live) setError(errorMessage(problem)); });
    void listChildren(scope).then(page => { if (live) setCandidates(page.objects.filter(item => item.kind === 'table' && item.name !== object.name)); })
      .catch(problem => { if (live) setError(errorMessage(problem)); });
    return () => { live = false; };
  }, [object]);

  function clearReview() { setPreview(undefined); setCompleted(0); setError(''); setNotice(''); }

  function update(entry: Settings, change: Partial<Settings>) {
    clearReview();
    setChosen(current => current.map(table => table === entry ? { ...table, ...change } : table));
  }

  function updateColumn(entry: Settings, column: string, patch?: Partial<ColumnRule> & { rule?: Rule }) {
    const previous = entry.columns.find(rule => rule.column === column);
    const columns = entry.columns.filter(rule => rule.column !== column);
    if (patch) columns.push({ column, unique: false, nullPercent: 0, rule: { kind: 'null' }, ...previous, ...patch });
    update(entry, { columns });
  }

  async function perform(action: () => Promise<void>) {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(true); setError('');
    try { await action(); } catch (problem) { setError(errorMessage(problem)); }
    finally { busyRef.current = false; setBusy(false); }
  }

  return <TableDialog title="Data Generator" description={`${profile?.label ?? object.database} · ${qualifiedName(object, engine)}`} onClose={onClose} busy={busy} className="schema-dialog data-dialog">
    <div className="data-tool-body">
      {error && <p role="alert" className="notice-error">{error}</p>}
      {notice && <p role="status">{notice}</p>}
      {production && <p className="data-hint">{t('Production connections can preview and export synthetic data only.')}</p>}
      {readOnly && <p className="data-hint">{t('This connection is read-only for data tools.')}</p>}
      <fieldset disabled={busy} className="data-tool-actions">
        <label>{t('Seed')} <input className="tool-input" value={seed} inputMode="numeric" data-autofocus onChange={event => { setSeed(event.target.value); clearReview(); }} /></label>
        {available.length > 0 && <><label>{t('Additional table')} <select className="tool-input" value={candidate} onChange={event => setCandidate(event.target.value)}>
          <option value="">{t('Choose a table')}</option>{available.map(table => <option key={table.name} value={table.name}>{table.name}</option>)}
        </select></label><button className="quiet-button" disabled={!candidate || chosen.length >= 20} onClick={() => void perform(async () => {
          const table = available.find(item => item.name === candidate);
          if (!table) return;
          const relation = await managementTable(table, true);
          clearReview(); setChosen(current => [...current, settings(relation)]); setCandidate('');
        })}>{t('Add table')}</button></>}
      </fieldset>
      {chosen.map((table, index) => <details open={index === 0 || undefined} className="generator-table" key={objectKey(table.relation.object)}>
        <summary>{qualifiedName(table.relation.object, engine)}</summary>
        <fieldset disabled={busy} className="data-tool-body">
          <div className="data-tool-actions"><label>{t('Rows to generate')} <input className="tool-input" type="number" min={1} max={2000} value={table.rows} onChange={event => update(table, { rows: Number(event.target.value) })} /></label>
            {index > 0 && <button className="quiet-button" onClick={() => { clearReview(); setChosen(current => current.filter(item => item !== table)); }}>{t('Remove table')}</button>}</div>
          <div className="data-table-scroll" tabIndex={0}><table className="tool-table generator-rules"><thead><tr>{['Column', 'Rule', 'Settings', 'Unique', 'NULL %'].map(label => <th scope="col" key={label}>{t(label)}</th>)}</tr></thead>
            <tbody>{table.relation.columns.filter(writable).map(column => {
              const entry = table.columns.find(rule => rule.column === column.name);
              const tag = `${table.relation.object.name}.${column.name}`;
              const rule = entry?.rule;
              return <tr key={column.name}><th scope="row"><span>{column.name}</span> <small>{column.dataType}</small></th>
                <td><select className="tool-input" aria-label={`${tag} · ${t('Rule')}`} value={rule?.kind ?? 'skip'} onChange={event => {
                  const kind = event.target.value as RuleKind;
                  updateColumn(table, column.name, kind === 'skip' ? undefined : { rule: defaultRule(kind, isBoolean(column.dataType.toLowerCase())), nullPercent: 0 });
                }}>{Object.entries(kinds).map(([kind, label]) => <option key={kind} value={kind}>{t(label)}</option>)}</select></td>
                <td>{rule?.kind === 'integer' && <div className="data-tool-actions"><input className="tool-input" inputMode="numeric" aria-label={`${tag} · ${t('Minimum')}`} value={rule.minimum} onChange={event => updateColumn(table, column.name, { rule: { ...rule, minimum: event.target.value } })} />
                  <input className="tool-input" inputMode="numeric" aria-label={`${tag} · ${t('Maximum')}`} value={rule.maximum} onChange={event => updateColumn(table, column.name, { rule: { ...rule, maximum: event.target.value } })} /></div>}
                  {rule?.kind === 'text' && <input className="tool-input" aria-label={`${tag} · ${t('Synthetic text prefix')}`} value={rule.prefix} maxLength={128} onChange={event => updateColumn(table, column.name, { rule: { ...rule, prefix: event.target.value } })} />}
                  {rule?.kind === 'date' && <div className="data-tool-actions"><input className="tool-input" type="date" aria-label={`${tag} · ${t('First date')}`} value={rule.first} onChange={event => updateColumn(table, column.name, { rule: { ...rule, first: event.target.value } })} />
                    <input className="tool-input" type="number" min={1} aria-label={`${tag} · ${t('Days in range')}`} value={rule.days} onChange={event => updateColumn(table, column.name, { rule: { ...rule, days: Number(event.target.value) } })} /></div>}</td>
                <td>{entry && rule?.kind !== 'null' && <input type="checkbox" aria-label={`${tag} · ${t('Unique')}`} checked={entry.unique} onChange={event => updateColumn(table, column.name, { unique: event.target.checked })} />}</td>
                <td>{entry && column.nullable && !table.relation.primaryKey.includes(column.name) && rule?.kind !== 'null' && rule?.kind !== 'foreignKey' && <input type="number" className="tool-input" min={0} max={100} aria-label={`${tag} · ${t('NULL %')}`} value={entry.nullPercent} onChange={event => updateColumn(table, column.name, { nullPercent: Number(event.target.value) })} />}</td></tr>;
            })}</tbody></table></div>
          {table.relation.foreignKeys.map(foreign => <p className="data-hint" key={foreign.name}>{foreign.columns.join(', ')} → {qualifiedName(foreign.target, engine)} ({foreign.targetColumns.join(', ')})</p>)}
        </fieldset>
      </details>)}
      <div className="data-tool-actions"><button className="primary-button" disabled={busy || !chosen.length || rowCount > 2000 || chosen.some(entry => entry.rows < 1 || !Number.isInteger(entry.rows))} onClick={() => void perform(async () => {
        clearReview();
        const tables = chosen.map(({ relation, rows, columns }) => ({ object: relation.object, rows, columns }));
        setPreview(await invoke<Preview>('preview_data_generator', { seed, tables }));
      })}>{t('Preview generated rows')}</button></div>
      {preview && <section className="data-tool-body" aria-label={t('Generated data preview')}>
        <p className="data-hint">{t('Seed')} {preview.seed} · {t('Generator version')} {preview.version} · {t('First 20 rows per table')}</p>
        {next && preview.warningThreshold != null && next.rows > preview.warningThreshold && <p className="data-hint">{t('This table exceeds the affected-row warning threshold.')} {preview.warningThreshold} {t('rows')}</p>}
        {preview.tables.map((table, index) => <details key={objectKey(table.object)} open={index === completed || undefined}>
          <summary>{qualifiedName(table.object, engine)} · {table.rows} {t('rows')}{index < completed ? ` · ${t('Committed')}` : ''}</summary>
          <ManagementSample columns={table.columns} rows={table.sample} />
        </details>)}
        <div className="data-tool-actions">
          <button className="quiet-button" disabled={busy} onClick={() => void perform(async () => {
            if (await invoke<boolean>('save_data_generator_script', { token: preview.token })) setNotice(t('Generated SQL script saved.'));
          })}>{t('Save SQL script')}</button>
          {next && <button className="primary-button" disabled={busy || production || readOnly || !profile} onClick={() => void perform(async () => {
            try {
              const report = await invoke<ImportReport>('apply_data_generator', { token: preview.token, table: next.object });
              setCompleted(completed + 1); setNotice(`${report.inserted} ${t('rows imported')} · ${qualifiedName(next.object, engine)}`);
            } catch (problem) { setPreview(undefined); throw problem; }
          })}>{t('Import generated rows into')} {qualifiedName(next.object, engine)} · {next.rows} {t('rows')}</button>}
        </div>
        <p className="data-hint">{t('Each table is approved and committed separately, in foreign key order.')}</p>
      </section>}
    </div>
  </TableDialog>;
}
