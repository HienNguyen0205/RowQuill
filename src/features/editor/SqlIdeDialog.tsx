import { ArrowRight, FileSearch, LoaderCircle, PencilLine } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import { useMessage } from '../../app/strings';
import { inspectSql, renameSqlSymbol } from '../../ipc/client';
import { errorMessage, type Engine, type SqlEdit, type SqlFix, type SqlInspection } from '../../ipc/contracts';
import { TableDialog } from '../table/EditDiff';
import './sqlIde.css';

export interface IdeRequest {
  mode: 'inspect' | 'rename';
  tabId: string;
  text: string;
  cursor: number;
  engine: Engine;
  connectionId?: string;
}

function location(text: string, offset: number) {
  const line = text.slice(0, offset);
  return [line.split('\n').length, offset - line.lastIndexOf('\n')];
}

export function SqlIdeDialog({ request, onClose, onInspect, onApply, onJump }: {
  request: IdeRequest; onClose: () => void; onInspect: (report: SqlInspection) => void;
  onApply: (edits: SqlEdit[]) => boolean; onJump: (start: number, end: number) => void;
}) {
  const t = useMessage();
  const [report, setReport] = useState<SqlInspection>();
  const [name, setName] = useState('');
  const [preview, setPreview] = useState<SqlFix>();
  const [excluded, setExcluded] = useState(new Set<number>());
  const [busy, setBusy] = useState(request.mode === 'inspect');
  const [error, setError] = useState('');
  const previewList = useRef<HTMLFieldSetElement>(null);
  const firstFix = useRef<HTMLDivElement>(null);
  const reportCallback = useRef(onInspect);
  const alive = useRef(false);
  reportCallback.current = onInspect;

  useEffect(() => {
    alive.current = true;
    if (request.mode === 'inspect') {
      let current = true;
      void inspectSql(request.text, request.cursor, request.engine, request.connectionId)
        .then(data => { if (current) { setReport(data); reportCallback.current(data); } })
        .catch(issue => { if (current) setError(errorMessage(issue)); })
        .finally(() => { if (current) setBusy(false); });
      return () => { current = false; alive.current = false; };
    }
    return () => { alive.current = false; };
  }, [request]);

  useEffect(() => {
    if (preview) previewList.current?.querySelector<HTMLInputElement>('input')?.focus();
    else if (report) firstFix.current?.querySelector<HTMLButtonElement>('button')?.focus();
  }, [preview, report]);

  function showPreview(fix: SqlFix) {
    setExcluded(new Set());
    setError('');
    setPreview(fix);
  }

  async function previewRename() {
    setBusy(true); setError(''); setPreview(undefined);
    try {
      const plan = await renameSqlSymbol(request.text, request.cursor, name);
      if (alive.current) showPreview({ label: `${plan.name} → ${name}`, edits: plan.edits });
    } catch (issue) { if (alive.current) setError(errorMessage(issue)); }
    finally { if (alive.current) setBusy(false); }
  }

  const selected = preview?.edits.filter((_, index) => !excluded.has(index)) ?? [];
  return <TableDialog title={request.mode === 'inspect' ? 'Inspect SQL' : 'Rename SQL symbol'} onClose={onClose} className="ide-dialog">
    <div className="ide-body">
      {request.mode === 'rename' && <form className="ide-rename" onSubmit={event => { event.preventDefault(); if (!busy && name.trim()) void previewRename(); }}>
        <label>{t('New name')}<input data-autofocus value={name} disabled={busy}
          onChange={event => { setName(event.target.value); setPreview(undefined); setError(''); }} /></label>
        <button className="primary-button" disabled={busy || !name.trim()}><PencilLine size={15} /> {t('Preview rename')}</button>
      </form>}
      {busy && <p className="ide-status" role="status"><LoaderCircle size={15} className="spin" /> {t('Analyzing SQL…')}</p>}
      {error && <p className="notice-error ide-status" role="alert">{error}</p>}
      {report && !preview && <div className="ide-findings" ref={firstFix}>
        {report.partial && <p role="status">{t('Some checks are unavailable for this dialect, SQL scope, or database permissions.')}</p>}
        {report.issues.length === 0 && <p className="ide-status" role="status"><FileSearch size={17} />
          {t(report.semantic ? 'No findings in the inspected scope.' : 'The parser accepted the statement. Semantic checks are unavailable for this scope.')}</p>}
        {report.issues.map(issue => {
          const [line, column] = location(request.text, issue.startUtf16);
          return <article key={`${issue.code}:${issue.startUtf16}`}>
            <header><span className="ide-location">{line}:{column}</span><strong>{t(issue.message)}</strong></header>
            <div>
              {issue.fixes.map(fix => <button className="quiet-button" key={fix.label} onClick={() => showPreview(fix)}>{t(fix.label)}</button>)}
              <button className="quiet-button" onClick={() => onJump(issue.startUtf16, issue.endUtf16)}>{t('Go to SQL')}</button>
            </div>
          </article>;
        })}
      </div>}
      {preview && <fieldset className="ide-edits" ref={previewList}>
        <legend>{preview.label} · {selected.length}/{preview.edits.length} {t('edits selected')}</legend>
        {preview.edits.map((edit, index) => {
          const [line, column] = location(request.text, edit.startUtf16);
          return <label key={edit.startUtf16} className={excluded.has(index) ? 'ide-excluded' : ''}>
            <input type="checkbox" checked={!excluded.has(index)} onChange={event => {
              const checked = event.currentTarget.checked;
              setExcluded(current => {
                const next = new Set(current);
                if (checked) next.delete(index); else next.add(index);
                return next;
              });
            }} />
            <span className="ide-location">{line}:{column}</span>
            <del>{edit.original}</del><ArrowRight size={14} aria-hidden="true" /><ins>{edit.replacement}</ins>
            {edit.declaration && <small>{t('Declaration')}</small>}
          </label>;
        })}
      </fieldset>}
    </div>
    {preview && <footer className="ide-footer">
      {request.mode === 'inspect' ? <button className="quiet-button" onClick={() => setPreview(undefined)}>{t('Back to findings')}</button> :
        <span role="status">{excluded.size > 0 && t('Some occurrences will keep the original name.')}</span>}
      <button className="primary-button" disabled={!selected.length} onClick={() => {
        if (!onApply(selected)) setError(t('The SQL draft changed. Reopen this tool before applying edits.'));
      }}>{t('Apply selected edits')}</button>
    </footer>}
  </TableDialog>;
}
