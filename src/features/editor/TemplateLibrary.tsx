import { useEffect, useMemo, useState } from 'react';
import { ignoreShortcut, keyboardShortcut, shortcutLabel } from '../../app/actions';
import { useMessage } from '../../app/strings';
import * as ipc from '../../ipc/client';
import { errorMessage, type ConnectionProfile, type Engine, type ObjectRef, type QueryTemplate, type TemplateChange } from '../../ipc/contracts';
import { engineNames, engineOf } from '../connections/connections';
import { databaseRef, objectKey, qualifiedName } from '../explorer/objectSearch';
import { TableDialog } from '../table/EditDiff';
import { builtInTemplates, expandTemplate, variablesForTemplate } from './template';

const builtIns = builtInTemplates();
const templateId = () => crypto.randomUUID();

function useChildren(parent: ObjectRef | undefined) {
  const [response, setResponse] = useState<{ parent: ObjectRef; objects: ObjectRef[]; error?: string }>();
  useEffect(() => {
    if (!parent) return;
    let live = true;
    void ipc.listChildren(parent).then(page => {
      if (live) setResponse({ parent, objects: page.objects });
    }).catch(reason => { if (live) setResponse({ parent, objects: [], error: errorMessage(reason) }); });
    return () => { live = false; };
  }, [parent]);
  return parent && response?.parent === parent ? response : undefined;
}

function TemplateCatalog({ profile, needColumn, onPick }: {
  profile: ConnectionProfile;
  needColumn: boolean;
  onPick: (table?: ObjectRef, column?: ObjectRef) => void;
}) {
  const t = useMessage();
  const database = useMemo(() => databaseRef(profile), [profile]);
  const schemas = useChildren(database);
  const [schemaKey, setSchemaKey] = useState('');
  const [tableKey, setTableKey] = useState('');
  const [columnKey, setColumnKey] = useState('');
  const schema = schemas?.objects.find(item => objectKey(item) === schemaKey && item.kind === 'schema');
  const relations = useChildren(schema);
  const table = relations?.objects.find(item => objectKey(item) === tableKey && (item.kind === 'table' || item.kind === 'view'));
  const columns = useChildren(needColumn ? table : undefined);
  const column = columns?.objects.find(item => objectKey(item) === columnKey && item.kind === 'column');

  useEffect(() => { onPick(table, column); }, [table, column, onPick]);

  return <fieldset className="parameter-presets template-catalog">
    <legend>{t('Template identifiers')}</legend>
    <label>{t('Schema')}<select value={schema ? schemaKey : ''} onChange={event => {
      setSchemaKey(event.target.value); setTableKey(''); setColumnKey('');
    }}><option value="">{t('Choose schema')}</option>
      {schemas?.objects.filter(item => item.kind === 'schema').map(item => <option key={objectKey(item)} value={objectKey(item)}>{item.name}</option>)}
    </select></label>
    <label>{t('Table')}<select value={table ? tableKey : ''} disabled={!relations} onChange={event => { setTableKey(event.target.value); setColumnKey(''); }}>
      <option value="">{t('Choose table or view')}</option>
      {relations?.objects.filter(item => item.kind === 'table' || item.kind === 'view').map(item => <option key={objectKey(item)} value={objectKey(item)}>{qualifiedName(item, engineOf(profile))}</option>)}
    </select></label>
    {needColumn && <label>{t('Column')}<select value={column ? columnKey : ''} disabled={!columns} onChange={event => setColumnKey(event.target.value)}>
      <option value="">{t('Choose column')}</option>
      {columns?.objects.filter(item => item.kind === 'column').map(item => <option key={objectKey(item)} value={objectKey(item)}>{item.name}</option>)}
    </select></label>}
    {[schemas, relations, columns].map((item, i) => item?.error && <p key={i} role="alert">{item.error}</p>)}
  </fieldset>;
}

export function TemplateLibrary({ templates, initial, sql, profile, engine, close, mutate, conflict, insert, open }: {
  templates: QueryTemplate[];
  initial?: string;
  sql: string;
  profile?: ConnectionProfile;
  engine: Engine;
  close: () => void;
  mutate: (change: TemplateChange) => Promise<void>;
  conflict: (id: string, shortcut: string) => string | undefined;
  insert?: (sql: string) => void;
  open: (title: string, sql: string) => void;
}) {
  const t = useMessage();
  const [query, setQuery] = useState('');
  const [engineFilter, setEngineFilter] = useState<Engine | 'all'>('all');
  const [groupFilter, setGroupFilter] = useState('');
  const [selected, setSelected] = useState(initial ?? '');
  const [draft, setDraft] = useState<QueryTemplate>();
  const [picked, setPicked] = useState<{ table?: ObjectRef; column?: ObjectRef }>();
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);

  const all = [...builtIns, ...templates].sort((a, b) => a.group.localeCompare(b.group) || a.name.localeCompare(b.name));
  const groups = [...new Set(all.map(item => item.group))];
  const active = all.find(item => item.id === selected);
  const templateEngine = active?.engine ?? engine;
  const readOnly = !!active?.id.startsWith('builtin-');

  function choose(id: string) {
    setSelected(id);
    setDraft(undefined);
    setPicked(undefined);
    setError('');
  }

  function changeDraft(patch: Partial<QueryTemplate>) {
    setDraft(current => current ? { ...current, ...patch } : current);
    setError('');
  }

  function keyConflict(id: string, key: string) {
    const collision = conflict(id, key);
    return collision ? t('{shortcut} is already used by {action}.').replace('{shortcut}', shortcutLabel(key)).replace('{action}', collision) : '';
  }

  async function save() {
    if (!draft || !draft.name.trim() || !draft.sql.trim()) return;
    try {
      if (draft.shortcut) {
        const collision = keyConflict(draft.id, draft.shortcut);
        if (collision) { setError(collision); return; }
      }
      if (draft.engine) variablesForTemplate(draft.sql, draft.engine);
      else for (const dialect of ['postgres', 'mysql', 'sqlite'] as const) variablesForTemplate(draft.sql, dialect);
      setBusy(true);
      await mutate({ kind: 'save', template: draft });
      choose(draft.id);
    } catch (reason) { setError(errorMessage(reason)); }
    finally { setBusy(false); }
  }

  async function remove(id: string) {
    setBusy(true);
    try { await mutate({ kind: 'delete', id }); choose(''); }
    catch (reason) { setError(errorMessage(reason)); }
    finally { setBusy(false); }
  }

  let fields: ReturnType<typeof variablesForTemplate> = [];
  let preview: string | undefined;
  const mismatch = !!active?.engine && active.engine !== engine;
  let syntaxError = '';
  if (active && !draft) {
    try {
      fields = variablesForTemplate(active.sql, templateEngine);
      if (!mismatch && (!fields.length || (picked?.table && (!fields.includes('column') || picked.column)))) {
        const identifiers = picked?.table ? { table: [picked.table.schema, picked.table.name].filter((part): part is string => !!part), column: picked.column?.name } : {};
        preview = expandTemplate(active.sql, identifiers, templateEngine);
      }
    } catch (reason) { syntaxError = errorMessage(reason); }
  }

  const pick = useMemo(() => (table?: ObjectRef, column?: ObjectRef) => setPicked({ table, column }), []);

  return <TableDialog title="Query templates" onClose={close} busy={busy}>
    <div className="table-dialog-content template-library">
      <div className="template-filters">
        <input aria-label={t('Find templates')} placeholder={t('Find templates')} data-autofocus value={query} onChange={event => setQuery(event.target.value)} />
        <select aria-label={t('Filter templates by engine')} value={engineFilter} onChange={event => setEngineFilter(event.target.value as typeof engineFilter)}>
          <option value="all">{t('All engines')}</option>
          {Object.entries(engineNames).map(([value, label]) => <option key={value} value={value}>{label}</option>)}
        </select>
        <select aria-label={t('Filter templates by group')} value={groupFilter} onChange={event => setGroupFilter(event.target.value)}>
          <option value="">{t('All groups')}</option>{groups.map(group => <option key={group} value={group}>{t(group)}</option>)}
        </select>
        <button className="quiet-button" type="button" disabled={busy} onClick={() => {
          choose(''); setDraft({ id: templateId(), name: '', group: '', engine: null, sql, shortcut: null });
        }}>{t('New template')}</button>
      </div>
      <div className="template-options" aria-label={t('Available templates')}>
        {all.filter(item => (!groupFilter || groupFilter === item.group) && (engineFilter === 'all' || !item.engine || item.engine === engineFilter) &&
          (t(item.name) + ' ' + t(item.group)).toLocaleLowerCase().includes(query.trim().toLocaleLowerCase()))
          .map(item => <button type="button" className="quiet-button" aria-pressed={selected === item.id} key={item.id} onClick={() => choose(item.id)}>
            <strong>{t(item.name)}</strong><small>{t(item.group)} {item.shortcut && <kbd>{shortcutLabel(item.shortcut)}</kbd>}</small></button>)}
      </div>
      {error && <p role="alert" className="notice-error">{error}</p>}
      {draft ? <fieldset className="parameter-presets" disabled={busy}>
        <legend>{t('Template details')}</legend>
        <label>{t('Template name')}<input value={draft.name} maxLength={80} onChange={event => changeDraft({ name: event.target.value })} /></label>
        <label>{t('Group')}<input value={draft.group} maxLength={80} onChange={event => changeDraft({ group: event.target.value })} /></label>
        <label>{t('Database engine')}<select value={draft.engine ?? ''} onChange={event => changeDraft({ engine: (event.target.value || null) as Engine | null })}>
          <option value="">{t('All engines')}</option>{Object.entries(engineNames).map(([value,label]) => <option value={value} key={value}>{label}</option>)}
        </select></label>
        <label>{t('Template shortcut')}<input readOnly placeholder={t('Unassigned')} value={shortcutLabel(draft.shortcut ?? undefined)} onKeyDown={event => {
          if (ignoreShortcut(event.nativeEvent) || ['Tab', 'Escape','Shift','Control','Alt','Meta'].includes(event.key)) return;
          event.preventDefault(); event.stopPropagation();
          if (['Backspace','Delete'].includes(event.key) && !event.ctrlKey && !event.metaKey && !event.altKey) { changeDraft({ shortcut: null }); return; }
          if (!event.ctrlKey && !event.metaKey && !event.altKey) { setError(t('Use a modifier key.')); return; }
          const shortcut = keyboardShortcut(event.nativeEvent);
          const collision = keyConflict(draft.id, shortcut);
          if (collision) setError(collision);
          else changeDraft({ shortcut });
        }} /></label>
        <label className="template-edit-sql">{t('Template SQL')}<textarea value={draft.sql} rows={6} spellCheck={false} onChange={event => changeDraft({ sql: event.target.value })} /></label>
        <button type="button" className="primary-button" disabled={!draft.name.trim() || !draft.sql.trim()} onClick={() => void save()}>{t('Save template')}</button>
      </fieldset> : active && <>
        <div className="template-filters">
          {readOnly ? <button type="button" className="quiet-button" onClick={() => setDraft({ ...active, name: t(active.name), group: '', id: templateId() })}>{t('Duplicate template')}</button>
            : <><button type="button" className="quiet-button" onClick={() => setDraft({ ...active })}>{t('Edit template')}</button>
              <button type="button" className="quiet-button" disabled={busy} onClick={() => void remove(active.id)}>{t('Delete template')}</button></>}
        </div>
        {syntaxError && <p role="alert">{syntaxError}</p>}
        {mismatch && <p>{t('This template requires a different database engine.')}</p>}
        {!mismatch && !!fields.length && (profile
          ? <TemplateCatalog key={profile.id + ':' + active.id} profile={profile} needColumn={fields.includes('column')} onPick={pick} />
          : <p>{t('Select a connection to choose template identifiers.')}</p>)}
        <pre className="plan-sql" aria-label={t('Template preview')}>{preview ?? active.sql}</pre>
      </>}
    </div>
    <footer className="dialog-footer"><button type="button" className="quiet-button" disabled={busy} onClick={close}>{t('Close')}</button>
      <div>
        <button type="button" className="quiet-button" disabled={!insert || !preview || busy} onClick={() => preview !== undefined && insert?.(preview)}>{t('Insert at cursor')}</button>
        <button type="button" className="primary-button" disabled={!preview || busy} onClick={() => active && preview && open(t(active.name), preview)}>{t('Open in new tab')}</button>
      </div>
    </footer>
  </TableDialog>;
}
