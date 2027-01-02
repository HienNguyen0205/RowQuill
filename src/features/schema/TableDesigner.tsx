import { useEffect, useRef, useState, type FormEvent } from 'react';
import { useMessage } from '../../app/strings';
import { errorMessage, type ObjectRef, type SchemaSnapshot } from '../../ipc/contracts';
import { openTableDesignDraft, previewTableDesign, type DesignColumn, type DesignEdit, type DesignKey, type DesignKeyKind, type DesignPreview, type DesignRequest } from '../../ipc/designAdvice';

const editNames = {
  addColumn: 'Add column', renameColumn: 'Rename column', alterColumn: 'Change column',
  dropColumn: 'Drop column', addKey: 'Add key or index', dropKey: 'Drop key or index',
} as const;
const keyNames = { primary: 'Primary key', unique: 'Unique', foreign: 'Foreign key', index: 'Index' };
const newColumn = (): DesignColumn => ({ name: '', dataType: 'TEXT', nullable: true, defaultValue: '' });
const columnNames = (text: string) => text.split('\n').filter(line => line.length > 0);

type DraftCallback = (scope: ObjectRef, sql: string, options: { title: string }) => void;

function describeEdit(edit: DesignEdit): string {
  switch (edit.kind) {
    case 'addColumn': case 'alterColumn': return edit.column.name;
    case 'renameColumn': return `${edit.from} → ${edit.to}`;
    case 'dropKey': case 'dropColumn': return edit.name;
    case 'addKey': return edit.key.name;
  }
}

export function TableDesigner({ snapshot, initialTable, onDraft, onReload }: {
  snapshot: SchemaSnapshot; initialTable?: string; onDraft: DraftCallback; onReload: () => void;
}) {
  const t = useMessage();
  const tables = snapshot.relations.filter(item => item.object.kind === 'table');
  const [mode, setMode] = useState<'create' | 'alter'>(initialTable ? 'alter' : 'create');
  const [table, setTable] = useState(initialTable ?? tables[0]?.object.name ?? '');
  const [newTable, setNewTable] = useState('');
  const [edits, setEdits] = useState<DesignEdit[]>([]);
  const [operation, setOperation] = useState<DesignEdit['kind']>('addColumn');
  const [column, setColumn] = useState(newColumn);
  const [from, setFrom] = useState('');
  const [rename, setRename] = useState('');
  const [keyKind, setKeyKind] = useState<DesignKeyKind>('primary');
  const [name, setName] = useState('');
  const [keys, setKeys] = useState('');
  const [target, setTarget] = useState('');
  const [targetKeys, setTargetKeys] = useState('');
  const [pending, setPending] = useState(false);
  const [preview, setPreview] = useState<{ request: DesignRequest; result: DesignPreview }>();
  const [error, setError] = useState('');
  const [stale, setStale] = useState(false);
  const live = useRef(false);
  const relation = tables.find(item => item.object.name === table);
  const tableName = mode === 'create' ? newTable : table;
  useEffect(() => { live.current = true; return () => { live.current = false; }; }, []);

  function clearPreview() { setPreview(undefined); setError(''); }

  function resetEdits() {
    setEdits([]); clearPreview(); setOperation('addColumn'); setColumn(newColumn());
    setFrom(''); setRename(''); setNames();
  }

  function setNames() { setName(''); setKeys(''); setTarget(''); setTargetKeys(''); }

  function pickOperation(next: DesignEdit['kind']) {
    setOperation(next); setFrom(''); setRename(''); setColumn(newColumn()); setNames();
  }

  function pickColumn(value: string) {
    setFrom(value);
    const before = relation?.columns.find(item => item.name === value);
    if (before) setColumn({ name: before.name, dataType: before.dataType, nullable: before.nullable, defaultValue: before.defaultValue });
  }

  function stage(event: FormEvent) {
    event.preventDefault();
    let edit: DesignEdit;
    if (operation === 'addColumn' || operation === 'alterColumn') {
      edit = { kind: operation, column: { ...column, defaultValue: column.defaultValue?.trim() || null } };
    } else if (operation === 'renameColumn') {
      edit = { kind: operation, from, to: rename };
    } else if (operation === 'dropColumn') {
      edit = { kind: operation, name: from };
    } else if (operation === 'dropKey') {
      edit = { kind: operation, name: keyKind === 'primary' ? 'PRIMARY' : name, keyKind };
    } else {
      const key: DesignKey = { kind: keyKind, name, columns: columnNames(keys) };
      if (keyKind === 'foreign') { key.targetTable = target; key.targetColumns = columnNames(targetKeys); }
      edit = { kind: 'addKey', key };
    }
    setEdits(current => [...current, edit]); clearPreview();
    setColumn(newColumn()); setFrom(''); setRename(''); setNames();
  }

  async function review() {
    const request: DesignRequest = {
      scope: snapshot.scope, table: tableName,
      design: mode === 'alter' ? { mode, edits } : {
        mode,
        columns: edits.flatMap(edit => edit.kind === 'addColumn' ? [edit.column] : []),
        keys: edits.flatMap(edit => edit.kind === 'addKey' ? [edit.key] : []),
      },
    };
    setPending(true); clearPreview();
    try {
      const result = await previewTableDesign(request);
      if (live.current) setPreview({ request, result });
    } catch (issue) {
      if (live.current) setError(errorMessage(issue));
    } finally {
      if (live.current) setPending(false);
    }
  }

  async function openDraft() {
    if (!preview?.result.sql) return;
    setPending(true); setError('');
    try {
      const sql = await openTableDesignDraft(preview.request, preview.result.catalogGeneration);
      if (live.current) onDraft(snapshot.scope, sql, { title: `${t('Table design')} · ${preview.request.table}` });
    } catch (issue) {
      if (!live.current) return;
      setError(errorMessage(issue));
      if ((issue as { code?: string } | null)?.code === 'table_design_stale') {
        setPreview(undefined); setStale(true);
      }
    } finally {
      if (live.current) setPending(false);
    }
  }

  const chooseColumn = ['renameColumn', 'alterColumn', 'dropColumn'].includes(operation);
  const editColumn = operation === 'addColumn' || operation === 'alterColumn';
  const editKey = operation === 'addKey' || operation === 'dropKey';
  return <section className="data-tool-body table-designer" aria-label={t('Table designer')}>
    <fieldset className="design-fields" disabled={pending || stale}>
      <label>{t('Design mode')}<select className="tool-input" value={mode} onChange={event => {
        setMode(event.target.value as typeof mode); resetEdits();
      }}>
        <option value="create">{t('Create table')}</option><option value="alter">{t('Alter table')}</option>
      </select></label>
      {mode === 'create'
        ? <label>{t('New table name')}<input className="tool-input" value={newTable} onChange={event => { setNewTable(event.target.value); clearPreview(); }} /></label>
        : <label>{t('Existing table')}<select className="tool-input" value={table} onChange={event => { setTable(event.target.value); resetEdits(); }}>
          {!tables.length && <option value="">{t('No tables')}</option>}
          {tables.map(item => <option key={item.object.name}>{item.object.name}</option>)}
        </select></label>}
    </fieldset>

    {mode === 'alter' && relation && <details className="design-existing">
      <summary>{t('Existing table definition')}</summary>
      <ul>
        {relation.columns.map(item => <li key={item.name}><code>{item.name}</code> {item.dataType}{item.nullable ? '' : ' NOT NULL'}{item.defaultValue && ` DEFAULT ${item.defaultValue}`}</li>)}
        {relation.primaryKey.length > 0 && <li>{t('Primary key')} ({relation.primaryKey.join(', ')})</li>}
        {relation.foreignKeys.map(key => <li key={key.name}>{t('Foreign key')} <code>{key.name}</code> ({key.columns.join(', ')}) → {key.target.name}</li>)}
        {Object.entries(relation.definitions).map(([label, definition]) => <li key={label}><strong>{label}</strong> {definition}</li>)}
      </ul>
    </details>}

    <form onSubmit={stage}>
      <fieldset className="design-fields" disabled={pending || stale || (mode === 'alter' && !relation)}>
        <legend>{t('Table change')}</legend>
        <label>{t('Operation')}<select className="tool-input" value={operation} onChange={event => pickOperation(event.target.value as DesignEdit['kind'])}>
          {Object.entries(editNames).filter(([kind]) => mode === 'alter' || kind === 'addColumn' || kind === 'addKey').map(([kind, label]) =>
            <option key={kind} value={kind}>{t(label)}</option>)}
        </select></label>
        {chooseColumn && <label>{t('Existing column')}<select className="tool-input" value={from} required onChange={event => pickColumn(event.target.value)}>
          <option value="">{t('Select column')}</option>
          {relation?.columns.map(item => <option key={item.name}>{item.name}</option>)}
        </select></label>}
        {operation === 'renameColumn' && <label>{t('New column name')}<input className="tool-input" value={rename} required onChange={event => setRename(event.target.value)} /></label>}
        {editColumn && <>
          {operation === 'addColumn' && <label>{t('Column name')}<input className="tool-input" value={column.name} required onChange={event => setColumn({ ...column, name: event.target.value })} /></label>}
          <label>{t('Data type')}<input className="tool-input" value={column.dataType} required onChange={event => setColumn({ ...column, dataType: event.target.value })} /></label>
          <label>{t('Default SQL value')}<input className="tool-input" value={column.defaultValue ?? ''} onChange={event => setColumn({ ...column, defaultValue: event.target.value })} /></label>
          <label className="design-checkbox"><input type="checkbox" checked={column.nullable} onChange={event => setColumn({ ...column, nullable: event.target.checked })} /> {t('Allow NULL')}</label>
        </>}
        {editKey && <>
          <label>{t('Key type')}<select className="tool-input" value={keyKind} onChange={event => setKeyKind(event.target.value as DesignKeyKind)}>
            {Object.entries(keyNames).map(([kind, label]) => <option key={kind} value={kind}>{t(label)}</option>)}
          </select></label>
          {(operation === 'addKey' || keyKind !== 'primary') && <label>{t('Key name')}<input className="tool-input" value={name} required onChange={event => setName(event.target.value)} /></label>}
          {operation === 'addKey' && <>
            <label>{t('Key columns, one per line')}<textarea className="tool-input" value={keys} required onChange={event => setKeys(event.target.value)} /></label>
            {keyKind === 'foreign' && <>
              <label>{t('Referenced table')}<select className="tool-input" required value={target} onChange={event => setTarget(event.target.value)}>
                <option value="">{t('Select table')}</option>
                {[...new Set([tableName, ...tables.map(item => item.object.name)])].filter(Boolean).map(item => <option key={item}>{item}</option>)}
              </select></label>
              <label>{t('Referenced columns, one per line')}<textarea className="tool-input" required value={targetKeys} onChange={event => setTargetKeys(event.target.value)} /></label>
            </>}
          </>}
        </>}
        <button className="quiet-button design-submit" disabled={edits.length >= 100} type="submit">{t('Add change')}</button>
      </fieldset>
    </form>

    {edits.length > 0 && <ul className="design-edits" aria-label={t('Staged table changes')}>
      {edits.map((edit, index) => <li key={index}>{t(editNames[edit.kind])} <code>{describeEdit(edit)}</code>
        <button className="quiet-button" aria-label={`${t('Remove change')} ${index + 1}`} disabled={pending || stale}
          onClick={() => { setEdits(edits.filter((_, other) => index !== other)); clearPreview(); }}>{t('Remove')}</button>
      </li>)}
    </ul>}
    <div className="data-tool-actions">
      <button className="quiet-button" disabled={pending || stale || !tableName || !edits.length} onClick={() => void review()}>{t('Preview table changes')}</button>
      {stale && <button className="quiet-button" onClick={onReload}>{t('Reload schema')}</button>}
      {preview?.result.sql && <button className="primary-button" disabled={pending} onClick={() => void openDraft()}>{t('Open table design draft')}</button>}
    </div>
    {pending && <p role="status">{t('Reading schema metadata…')}</p>}
    {error && <p className="notice-error" role="alert">{error}</p>}
    {preview && <div className="design-preview">
      {preview.result.changes.length > 0 && <table className="tool-table">
        <thead><tr><th>{t('Before')}</th><th>{t('After')}</th></tr></thead>
        <tbody>{preview.result.changes.map(({ before, after }, index) => <tr key={index}><td>{before ?? '—'}</td><td>{after ?? '—'}</td></tr>)}</tbody>
      </table>}
      {preview.result.warnings.length > 0 && <ul className="notice-warning">{preview.result.warnings.map(warning => <li key={warning}>{t(warning)}</li>)}</ul>}
      {preview.result.manual.length > 0 && <ul className="notice-warning">{preview.result.manual.map((reason, index) => <li key={index}>{t(reason)}</li>)}</ul>}
      {preview.result.sql && <pre tabIndex={0} aria-label={t('Table design SQL')}>{preview.result.sql}</pre>}
      {!preview.result.sql && !preview.result.manual.length && <p>{t('No table changes to draft.')}</p>}
    </div>}
  </section>;
}
