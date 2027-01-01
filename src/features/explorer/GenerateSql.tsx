import { useEffect, useState } from 'react';
import { useMessage } from '../../app/strings';
import * as ipc from '../../ipc/client';
import { errorMessage, type ObjectRef, type QueryParameterValues, type SqlTemplate, type TemplateKind } from '../../ipc/contracts';
import { TableDialog } from '../table/EditDiff';
import { generatedKeyKind } from '../editor/QueryParametersDialog';

const kinds: Record<TemplateKind, string> = { select: 'SELECT', insert: 'INSERT', update: 'UPDATE', delete: 'DELETE', create: 'CREATE TABLE' };
export interface GenerateRequest {
  object: ObjectRef;
  row?: Record<string, string | null>;
}

export function GenerateSql({ request, close, draft }: { request: GenerateRequest; close: () => void; draft: (sql: string, values?: QueryParameterValues) => void }) {
  const t = useMessage();
  const [kind, setKind] = useState<TemplateKind>('select');
  const [metadata, setMetadata] = useState<SqlTemplate>();
  const [checked, setChecked] = useState<string[]>();
  const [preview, setPreview] = useState<SqlTemplate>();
  const [useRow, setUseRow] = useState(false);
  const [busy, setBusy] = useState(true);
  const [error, setError] = useState('');
  const object = request.object;
  useEffect(() => {
    let live = true;
    void ipc.generateTableSql(object, 'select').then(result => {
      if (live) { setMetadata(result); setPreview(result); }
    }).catch(problem => { if (live) setError(errorMessage(problem)); }).finally(() => { if (live) setBusy(false); });
    return () => { live = false; };
  }, [object]);

  const allowsColumns = kind === 'select' || kind === 'insert' || kind === 'update';
  const columns = metadata?.columns.filter(column => kind === 'select' || column.writable) ?? [];
  const selected = checked ?? columns.map(column => column.name);
  const canSeed = !!request.row && (kind === 'update' || kind === 'delete') &&
    !!metadata?.keys.length && metadata.keys.every(key => Object.hasOwn(request.row!, key.column) && request.row![key.column] !== null);

  async function run(action: 'preview' | 'copy' | 'draft') {
    if (busy || (allowsColumns && !selected.length)) return;
    setError(''); setBusy(true);
    try {
      const result = await ipc.generateTableSql(object, kind, allowsColumns ? selected : undefined);
      if (action !== 'preview' && JSON.stringify(result) !== JSON.stringify(preview)) {
        setPreview(result);
        setError(t('The table definition changed. Review the updated SQL.'));
        return;
      }
      setPreview(result);
      if (action === 'copy') await navigator.clipboard.writeText(result.sql);
      if (action === 'draft') {
        const values: QueryParameterValues | undefined = useRow && canSeed ? Object.fromEntries(result.keys.map(key => {
          const value = request.row![key.column]!;
          return [key.parameter, { kind: generatedKeyKind(key.parameter) ?? 'text', value }];
        })) : undefined;
        draft(result.sql, values);
      }
    } catch (problem) { setError(errorMessage(problem)); }
    finally { setBusy(false); }
  }

  return <TableDialog title="Generate SQL" description={object.schema + '.' + object.name} busy={busy} onClose={close}>
    <div className="table-dialog-content input-stack">
      <label>{t('SQL template')} <select data-autofocus value={kind} disabled={busy} onChange={event => {
        setKind(event.target.value as TemplateKind); setChecked(undefined); setPreview(undefined); setUseRow(false); setError('');
      }}>{Object.entries(kinds).map(([value, label]) => <option key={value} value={value} disabled={(value === 'delete' || value === 'update') && !metadata?.keys.length}>{label}</option>)}</select></label>
      {allowsColumns && <fieldset className="template-columns"><legend>{t('Columns')}</legend>{columns.map(column => <label key={column.name}>
        <input type="checkbox" checked={selected.includes(column.name)} disabled={busy} onChange={() => {
          setChecked(selected.includes(column.name) ? selected.filter(name => name !== column.name) : [...selected, column.name]);
          setPreview(undefined);
        }} /> {column.name}</label>)}</fieldset>}
      {canSeed && <label><input type="checkbox" checked={useRow} onChange={event => setUseRow(event.target.checked)} /> {t('Use selected row for key parameters')}</label>}
      {metadata && !metadata.keys.length && <p>{t('UPDATE and DELETE require a primary key.')}</p>}
      {preview?.reconstructed && <p className="notice-warning">{t('Reconstructed from PostgreSQL catalog')}</p>}
      {preview && <pre className="plan-sql" aria-label={t('Generated SQL')}>{preview.sql}</pre>}
      {error && <p className="notice-error" role="alert">{error}</p>}
      {busy && <p role="status">{t('Loading schema definition…')}</p>}
    </div>
    <footer className="dialog-footer"><button type="button" className="quiet-button" disabled={busy} onClick={close}>{t('Cancel')}</button>
      <div><button type="button" className="quiet-button" disabled={busy || !metadata || (allowsColumns && !selected.length)} onClick={() => void run('preview')}>{t('Preview')}</button>
      <button type="button" className="quiet-button" disabled={busy || !preview} onClick={() => void run('copy')}>{t('Copy SQL')}</button>
      <button type="button" className="primary-button" disabled={busy || !preview} onClick={() => void run('draft')}>{t('Open SQL draft')}</button></div>
    </footer>
  </TableDialog>;
}
