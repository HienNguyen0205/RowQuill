import { ArrowRight, Copy, FileCode2, GitCompareArrows, ListFilter, LoaderCircle, RefreshCw, Table2, Workflow } from 'lucide-react';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useMessage } from '../../app/strings';
import { compareSchemas, loadSchema } from '../../ipc/client';
import { errorMessage, type ConnectionProfile, type ObjectRef, type QueryParameterValues, type SchemaChange, type SchemaDiff, type SchemaSnapshot } from '../../ipc/contracts';
import { TableDialog } from '../table/EditDiff';
import { ErDiagram } from './ErDiagram';
import { QueryBuilder } from './QueryBuilder';
import { relationKey } from './diagramLayout';
import { SchemaSelector } from './SchemaSelector';
import { TableDesigner } from './TableDesigner';
import './schema.css';

export type SchemaMode = 'diagram' | 'compare' | 'designer' | 'builder';
const changeNames = { added: 'Added', removed: 'Removed', changed: 'Changed' } as const;

export function SchemaTools({ initialMode, initial, activeProfile, profiles, onClose, onOpen, onDetails, onDraft }: {
  initialMode: SchemaMode; initial?: ObjectRef; activeProfile?: string; profiles: ConnectionProfile[];
  onClose: () => void; onOpen: (object: ObjectRef) => void; onDetails: (object: ObjectRef) => void; onDraft: (scope: ObjectRef, sql: string, options?: { title?: string; bindings?: QueryParameterValues }) => void;
}) {
  const t = useMessage();
  const [mode, setMode] = useState(initialMode);
  const [source, setSource] = useState<ObjectRef>();
  const [target, setTarget] = useState<ObjectRef>();
  const [diagram, setDiagram] = useState<SchemaSnapshot>();
  const [builderOpened, setBuilderOpened] = useState(initialMode === 'builder');
  const [querySeed, setQuerySeed] = useState<{ object: ObjectRef; sequence: number }>();
  const seedSequence = useRef(0);
  const [diff, setDiff] = useState<SchemaDiff>();
  const [pending, setPending] = useState(false);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [refresh, setRefresh] = useState(0);
  const [preview, setPreview] = useState(false);
  const [filter, setFilter] = useState<SchemaChange['kind'] | ''>('');
  const generation = useRef(0);
  const initialScope = useMemo(() => initial?.kind === 'table' && initial.schema
    ? { ...initial, kind: 'schema' as const, name: initial.schema } : initial, [initial]);
  const changeSource = useCallback((scope?: ObjectRef) => { generation.current++; setSource(scope); setDiagram(undefined); setQuerySeed(undefined); setDiff(undefined); setPending(false); setError(''); }, []);
  const changeTarget = useCallback((scope?: ObjectRef) => { generation.current++; setTarget(scope); setDiff(undefined); setPending(false); setError(''); }, []);
  useEffect(() => () => { generation.current++; }, []);

  const readSchema = mode !== 'compare';
  useEffect(() => {
    setDiagram(undefined);
    setQuerySeed(undefined);
    if (!readSchema || !source) return;
    let current = true;
    setPending(true); setError('');
    void loadSchema(source).then(snapshot => { if (current) setDiagram(snapshot); })
      .catch(issue => { if (current) setError(errorMessage(issue)); })
      .finally(() => { if (current) setPending(false); });
    return () => { current = false; };
  }, [readSchema, source, refresh]);

  function selectMode(next: SchemaMode) {
    if (mode === next) return;
    if (next === 'builder') setBuilderOpened(true);
    generation.current++; setMode(next); setError(''); setNotice('');
    if (next === 'compare' || mode === 'compare') setPending(false);
  }

  async function compare() {
    if (!source || !target) return;
    const request = ++generation.current;
    setPending(true); setError(''); setNotice(''); setDiff(undefined); setPreview(false); setFilter('');
    try { const result = await compareSchemas(source, target); if (generation.current === request) setDiff(result); }
    catch (issue) { if (generation.current === request) setError(errorMessage(issue)); }
    finally { if (generation.current === request) setPending(false); }
  }

  const same = source && target && source.connectionId === target.connectionId && source.name === target.name;
  const sql = diff?.changes.flatMap(change => change.sql ? [change.sql] : []).join('\n\n') ?? '';
  const manual = diff?.changes.filter(change => !change.sql).length ?? 0;
  return <TableDialog title="Schema tools" onClose={onClose} className="schema-dialog">
    <div className="schema-mode" aria-label={t('Schema tools')}>
      <button className="quiet-button" aria-pressed={mode === 'diagram'} onClick={() => selectMode('diagram')} data-autofocus><Workflow size={16} /> {t('ER diagram')}</button>
      <button className="quiet-button" aria-pressed={mode === 'builder'} onClick={() => selectMode('builder')}><ListFilter size={16} /> {t('Visual query builder')}</button>
      <button className="quiet-button" aria-pressed={mode === 'compare'} onClick={() => selectMode('compare')}><GitCompareArrows size={16} /> {t('Compare schemas')}</button>
      <button className="quiet-button" aria-pressed={mode === 'designer'} onClick={() => selectMode('designer')}><Table2 size={16} /> {t('Table designer')}</button>
    </div>
    <div className={`schema-scopes ${mode === 'compare' ? 'with-target' : ''}`}>
      <SchemaSelector profiles={profiles} initial={initialScope} label={mode === 'compare' ? 'Source' : mode === 'designer' ? 'Design target' : 'Diagram source'} preferredId={activeProfile} onChange={changeSource} />
      {mode === 'compare' ? <><ArrowRight size={17} className="schema-direction" aria-hidden="true" />
        <SchemaSelector profiles={profiles} label="Target" preferredId={profiles.find(item => item.id !== (initial?.connectionId ?? activeProfile ?? profiles[0]?.id))?.id ?? source?.connectionId} onChange={changeTarget} />
        <button className="primary-button schema-run" disabled={pending || !source || !target || !!same} onClick={() => void compare()}>{t('Compare')}</button>
      </> : <button className="quiet-button schema-run" disabled={pending || !source} onClick={() => setRefresh(value => value + 1)}><RefreshCw size={15} /> {t(mode === 'diagram' ? 'Reload diagram' : 'Reload schema')}</button>}
    </div>
    {error && <p className="notice-error tool-status" role="alert">{error}</p>}
    {pending && <p className="tool-status" role="status"><LoaderCircle size={15} className="spin" /> {t('Reading schema metadata…')}</p>}
    {diagram && <div hidden={mode !== 'diagram'}><ErDiagram key={relationKey(diagram.scope)} snapshot={diagram} onOpen={onOpen} onDetails={onDetails}
      onAddSource={object => { setQuerySeed({ object, sequence: ++seedSequence.current }); selectMode('builder'); }} /></div>}
    {builderOpened && diagram && <div hidden={mode !== 'builder'}><QueryBuilder key={relationKey(diagram.scope)} snapshot={diagram} seed={querySeed}
      onDraft={draft => onDraft(diagram.scope, draft.sql, { title: t('Query draft') + ' · ' + diagram.scope.name, bindings: draft.bindings })} /></div>}
    {mode === 'designer' && diagram && <TableDesigner key={`${diagram.scope.connectionId}:${diagram.scope.name}:${refresh}`} snapshot={diagram}
      initialTable={initial?.kind === 'table' && initial.connectionId === diagram.scope.connectionId && initial.schema === diagram.scope.name ? initial.name : undefined}
      onDraft={onDraft} onReload={() => setRefresh(value => value + 1)} />}
    {mode === 'compare' && same && <p className="tool-status">{t('Choose a different target schema.')}</p>}
    {mode === 'compare' && diff && <div className="schema-diff">
      <div className="schema-diff-bar">
        <button className="quiet-button" aria-pressed={!preview} onClick={() => { setPreview(false); setNotice(''); }}>{diff.changes.length} {t('changes')}</button>
        <button className="quiet-button" aria-pressed={preview} onClick={() => setPreview(true)}><FileCode2 size={15} /> {t('Migration preview')}</button>
        {!preview && <select aria-label={t('Filter schema changes')} value={filter} onChange={event => setFilter(event.target.value as typeof filter)}><option value="">{t('All changes')}</option>{Object.entries(changeNames).map(([value, label]) => <option value={value} key={value}>{t(label)}</option>)}</select>}
      </div>
      {preview ? <div className="migration-preview">
        <div className="migration-actions"><span>{manual} {t('changes to review manually')}</span><button className="quiet-button" disabled={!sql} onClick={() => void navigator.clipboard.writeText(sql).then(() => setNotice(t('SQL copied.'))).catch(issue => setNotice(errorMessage(issue)))}><Copy size={15} /> {t('Copy SQL')}</button>
          <button className="primary-button" disabled={!sql || !target} onClick={() => { if (target) onDraft(target, sql); }}>{t('Open migration draft')}</button></div>
        {notice && <p className="tool-status" role="status">{notice}</p>}
        {sql ? <pre tabIndex={0} aria-label={t('Migration SQL')}>{sql}</pre> : <p className="tools-empty">{t('No additive SQL is available for these changes.')}</p>}
        {manual > 0 && <details className="migration-manual">
          <summary>{t('Manual review')}</summary>
          <ul>{diff.changes.filter(change => !change.sql).map(change => <li key={JSON.stringify([change.object, change.item])}><strong>{change.object}</strong> · {change.item}</li>)}</ul>
        </details>}
      </div> : <div className="schema-changes" aria-label={t('Schema changes')}>
        {diff.changes.filter(change => !filter || change.kind === filter).map(change => <details key={JSON.stringify([change.object, change.item])}>
          <summary><span className={`diff-state ${change.kind}`}>{t(changeNames[change.kind])}</span><strong>{change.object}</strong><span>{change.item}</span><small>{t(change.sql ? 'SQL available' : 'Manual review')}</small></summary>
          <div className="schema-values"><section><h4>{t('Target now')}</h4><pre>{change.before ?? '—'}</pre></section><section><h4>{t('Source desired')}</h4><pre>{change.after ?? '—'}</pre></section></div>
        </details>)}
        {!diff.changes.some(change => !filter || change.kind === filter) && <p className="tools-empty">{t('No matching schema differences.')}</p>}
      </div>}
    </div>}
  </TableDialog>;
}
