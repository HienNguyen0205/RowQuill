import { GitMerge, LoaderCircle } from 'lucide-react';
import { useCallback, useEffect, useRef, useState } from 'react';
import { useMessage } from '../../app/strings';
import { primaryShortcut, shortcutLabel } from '../../app/actions';
import { cancelCrossSource, listChildren, previewCrossSource, runCrossSource } from '../../ipc/client';
import { errorMessage, type ConnectionProfile, type JoinInput, type JoinPreview, type JoinResult, type ObjectRef } from '../../ipc/contracts';
import type { Density } from '../results/gridModel';
import { ResultGrid } from '../results/ResultGrid';
import { SchemaSelector } from '../schema/SchemaSelector';
import { TableDialog } from '../table/EditDiff';
import '../schema/schema.css';
import './crossSource.css';

function useChildren(parent: ObjectRef | undefined, kind: 'table' | 'column') {
  const [state, setState] = useState<{ parent: ObjectRef; items: ObjectRef[]; error?: string }>();
  useEffect(() => {
    if (!parent) return;
    let current = true;
    void listChildren(parent).then(page => {
      if (current) setState({ parent, items: page.objects.filter(object => object.kind === kind) });
    }).catch(error => {
      if (current) setState({ parent, items: [], error: errorMessage(error) });
    });
    return () => { current = false; };
  }, [parent, kind]);
  const loaded = state?.parent === parent ? state : undefined;
  return { items: loaded?.items ?? [], error: loaded?.error, loading: !!parent && !loaded };
}

function JoinSelector({ profiles, label, preferredId, initialFocus, disabled, onChange }: {
  profiles: ConnectionProfile[]; label: string; preferredId?: string; initialFocus?: boolean;
  disabled: boolean; onChange: (input?: JoinInput) => void;
}) {
  const t = useMessage();
  const [schema, setSchema] = useState<ObjectRef>();
  const [table, setTable] = useState<ObjectRef>();
  const [key, setKey] = useState('');
  const tables = useChildren(schema, 'table');
  const columns = useChildren(table, 'column');
  const setScope = useCallback((next?: ObjectRef) => {
    setSchema(next); setTable(undefined); setKey(''); onChange();
  }, [onChange]);
  return <SchemaSelector profiles={profiles} label={label} preferredId={preferredId} onChange={setScope} initialFocus={initialFocus} disabled={disabled}>
    <label>{t('Table')}<select aria-label={`${t(label)} · ${t('Table')}`} disabled={!tables.items.length} value={table?.name ?? ''} onChange={event => {
      setTable(tables.items.find(item => item.name === event.target.value)); setKey(''); onChange();
    }}>
      <option value="">{t(tables.loading ? 'Loading tables…' : 'Select table')}</option>
      {tables.items.map(item => <option key={item.name} value={item.name}>{item.name}</option>)}
    </select></label>
    <label>{t('Key column')}<select aria-label={`${t(label)} · ${t('Key column')}`} disabled={!columns.items.length} value={key} onChange={event => {
      const next = event.target.value;
      setKey(next); onChange(table && next ? { object: table, key: next } : undefined);
    }}>
      <option value="">{t(columns.loading ? 'Loading columns…' : 'Select key column')}</option>
      {columns.items.map(item => <option key={item.name} value={item.name}>{item.name}{item.dataType && ` · ${item.dataType}`}</option>)}
    </select></label>
    {(tables.error || columns.error) && <p role="alert" className="notice-error">{tables.error || columns.error}</p>}
  </SchemaSelector>;
}

export function CrossSource({ profiles, activeId, density, onDensity, onClose }: {
  profiles: ConnectionProfile[]; activeId?: string; density: Density; onDensity: (density: Density) => void; onClose: () => void;
}) {
  const t = useMessage();
  const [left, setLeft] = useState<JoinInput>();
  const [right, setRight] = useState<JoinInput>();
  const [preview, setPreview] = useState<JoinPreview>();
  const [result, setResult] = useState<{ id: string; joined: JoinResult }>();
  const [busy, setBusy] = useState<'preview' | 'join' | 'cancel'>();
  const [feedback, setFeedback] = useState<{ error: boolean; text: string; needsPreview?: boolean }>({ error: false, text: '' });
  const job = useRef<{ id: string; cancelled: boolean } | undefined>(undefined);
  const previewId = useRef<string | undefined>(undefined);
  const exportId = useRef<string | undefined>(undefined);
  const previewButton = useRef<HTMLButtonElement>(null);
  const runButton = useRef<HTMLButtonElement>(null);
  const cancelButton = useRef<HTMLButtonElement>(null);
  const grid = useRef<HTMLElement>(null);
  const leftId = activeId ?? profiles[0]?.id;
  const rightId = profiles.find(profile => profile.id !== leftId)?.id;
  const same = left && right && left.object.connectionId === right.object.connectionId;
  const ready = !!left && !!right && !same;
  const localNumber = (value: number) => value.toLocaleString();

  const clearResult = useCallback(() => {
    if (exportId.current) { void cancelCrossSource(exportId.current).catch(() => {}); exportId.current = undefined; }
    setResult(undefined);
  }, []);
  const clearPreview = useCallback(() => {
    if (previewId.current) void cancelCrossSource(previewId.current).catch(() => {});
    previewId.current = undefined;
    setPreview(undefined);
  }, []);
  const reset = useCallback(() => { clearResult(); clearPreview(); setFeedback({ error: false, text: '' }); }, [clearResult, clearPreview]);
  const changeLeft = useCallback((input?: JoinInput) => { setLeft(input); reset(); }, [reset]);
  const changeRight = useCallback((input?: JoinInput) => { setRight(input); reset(); }, [reset]);
  useEffect(() => () => {
    const ids = [job.current?.id, previewId.current, exportId.current];
    job.current = undefined;
    for (const id of ids) if (id) void cancelCrossSource(id).catch(() => {});
  }, []);
  useEffect(() => {
    if (busy === 'preview' || busy === 'join') cancelButton.current?.focus();
    else if (!busy && result) grid.current?.querySelector<HTMLElement>('[role="grid"]')?.focus();
    else if (!busy && preview) runButton.current?.focus();
    else if (!busy && feedback.needsPreview) previewButton.current?.focus();
  }, [busy, feedback.needsPreview, preview, result]);

  async function perform(mode: 'preview' | 'join') {
    if (!left || !right || !ready || job.current || (mode === 'join' && !preview)) return;
    const token = { id: crypto.randomUUID(), cancelled: false };
    job.current = token;
    clearResult();
    if (mode === 'preview') clearPreview();
    setFeedback({ error: false, text: '' });
    setBusy(mode);
    try {
      if (mode === 'preview') {
        const plan = await previewCrossSource(token.id, { left, right });
        if (job.current === token && !token.cancelled) {
          previewId.current = plan.previewId;
          setPreview(plan);
        }
      } else {
        if (!preview) return;
        const joined = await runCrossSource(token.id, { left, right }, preview.previewId);
        if (job.current === token && !token.cancelled) {
          exportId.current = token.id;
          setResult({ id: token.id, joined });
        }
      }
    } catch (issue) {
      if (job.current === token && !token.cancelled) {
        const code = issue && typeof issue === 'object' && 'code' in issue ? issue.code : undefined;
        const needsPreview = code === 'join_preview_stale' || code === 'join_schema_changed';
        if (needsPreview) clearPreview();
        setFeedback({ error: true, text: errorMessage(issue), needsPreview });
      }
    } finally {
      if (job.current === token) {
        job.current = undefined;
        setBusy(undefined);
        if (token.cancelled) {
          void cancelCrossSource(token.id).catch(() => {});
          setFeedback({ error: false, text: 'Cross-source query cancelled.' });
        }
      } else {
        void cancelCrossSource(token.id).catch(() => {});
      }
    }
  }

  function cancel() {
    const token = job.current;
    if (!token || token.cancelled) return;
    token.cancelled = true;
    setBusy('cancel');
    void cancelCrossSource(token.id).catch(() => {});
  }

  const limited = result && (result.joined.left.byteLimited || result.joined.left.rowLimited ||
    result.joined.right.byteLimited || result.joined.right.rowLimited || result.joined.outputLimited);
  return <TableDialog title="Cross-source query" description="Match rows from two connections with an inner join." className="cross-source-dialog" onClose={onClose} busy={!!busy}>
    <div className="cross-source-content" onKeyDown={event => {
      if (event.nativeEvent.isComposing || (event.target as HTMLElement).closest('.export-dialog')) return;
      if ((event.ctrlKey || event.metaKey) && event.key === 'Enter' && ready && !busy) {
        event.preventDefault();
        void perform(preview ? 'join' : 'preview');
      }
    }}>
      <div className="cross-source-selectors">
        <JoinSelector label="Left source" profiles={profiles} preferredId={leftId} initialFocus disabled={!!busy} onChange={changeLeft} />
        <GitMerge className="schema-direction" size={18} aria-hidden="true" />
        <JoinSelector label="Right source" profiles={profiles} preferredId={rightId} disabled={!!busy} onChange={changeRight} />
      </div>
      {preview && <div className="join-preview" aria-label={t('Source preview')}>
        {(['left', 'right'] as const).map(side => {
          const source = preview[side];
          const input = side === 'left' ? left : right;
          const profile = profiles.find(item => item.id === input?.object.connectionId);
          return <section key={side} aria-label={t(side === 'left' ? 'Left source' : 'Right source')}>
            <header><strong>{profile?.label}</strong><span>{localNumber(source.rows)}{source.rowLimited ? '+' : ''} {t('rows available')}</span></header>
            <small className="join-target">{side === 'left' ? preview.leftTarget : preview.rightTarget}</small>
            <details><summary>{localNumber(source.columns.length)} {t('columns to read')}</summary><p>{source.columns.join(', ')}</p></details>
          </section>;
        })}
        <small>{t('Limits per run: {input} input rows per side, {output} output rows, {bytes} MiB per input or output, {cell} KiB per value.')
          .replace('{input}', localNumber(preview.inputRowLimit)).replace('{output}', localNumber(preview.outputRowLimit))
          .replace('{bytes}', localNumber(preview.byteLimit / 1024 ** 2)).replace('{cell}', localNumber(preview.cellByteLimit / 1024))}</small>
      </div>}
      <div className="join-toolbar">
        <div className="join-feedback">
          {same ? <span>{t('Choose two different connection profiles.')}</span> : !ready && <span>{t('Select a table and an integer or text key on each side.')}</span>}
          {busy && <span role="status"><LoaderCircle className="spin" size={15} />{t(busy === 'preview' ? 'Reading source previews…' : busy === 'join' ? 'Reading and joining rows…' : 'Cancelling cross-source query…')}</span>}
          {feedback.text && <span role={feedback.error ? 'alert' : 'status'} className={feedback.error ? 'notice-error' : ''}>{feedback.error ? feedback.text : t(feedback.text)}</span>}
        </div>
        <div className="join-actions">
          {busy ? <button ref={cancelButton} className="quiet-button" disabled={busy === 'cancel'} onClick={cancel}>{t('Cancel query')}</button> : <>
            <button ref={previewButton} className={preview ? 'quiet-button' : 'primary-button'} disabled={!ready} onClick={() => void perform('preview')}>{t('Preview sources')}</button>
            <button ref={runButton} className="primary-button" disabled={!preview || !ready} onClick={() => void perform('join')}>{t('Run join')} <kbd>{shortcutLabel(primaryShortcut('Enter'))}</kbd></button>
          </>}
        </div>
      </div>
      {result && <section className="join-results" aria-label={t('Joined rows')} ref={grid}>
        <div className="join-result-summary" role="status">
          <strong>{localNumber(result.joined.data.rows.length)} {t('joined rows')}</strong>
          {(['left', 'right'] as const).map(side => {
            const read = result.joined[side];
            return <span key={side}>{t(side === 'left' ? 'Left source' : 'Right source')} · {localNumber(read.rows)} {t('rows read')}
              {(read.rowLimited || read.byteLimited) && <span className="notice-warning"> · {t(read.byteLimited ? 'Size limit reached' : 'Row limit reached')}</span>}</span>;
          })}
          {result.joined.outputLimited && <span className="notice-warning">{t('Output limit reached')}</span>}
        </div>
        <ResultGrid key={result.id} rows={result.joined.data.rows} columns={result.joined.data.columns} masked={result.joined.masked} runId={result.id} density={density} onDensity={onDensity} truncated={!!limited} running={false} />
      </section>}
    </div>
  </TableDialog>;
}
