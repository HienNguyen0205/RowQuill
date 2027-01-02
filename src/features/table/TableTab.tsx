import { ArrowUpRight, ChevronLeft, ChevronRight, Filter, Plus, RefreshCw, Shield, Table2 } from 'lucide-react';
import { useEffect, useId, useMemo, useRef, useState } from 'react';
import { useMessage } from '../../app/strings';
import * as ipc from '../../ipc/client';
import { errorMessage, type BinaryCell, type EditOperation, type EditReport, type EditValues, type Engine, type ObjectRef, type TableBrowseRequest, type TableColumn, type TablePage } from '../../ipc/contracts';
import { ResultGrid } from '../results/ResultGrid';
import type { Density, SortOrder } from '../results/gridModel';
import { parseJsonDocument } from '../results/jsonDocument';
import { jsonIssue } from '../results/JsonViewer';
import { EditDiff, TableDialog, type PendingEdit } from './EditDiff';
import { filtersForKey, indexForeignKeys, referencesForCell } from './foreignKeys';
import type { ColumnRuleMap } from '../results/columnFilters';
import { maxTableEdits, planMatrix, planPaste, type PastePlan } from './gridPaste';
import './table.css';

function ValueInput({ column, value, onChange, label }: { column: TableColumn; value: string; onChange: (value: string) => void; label?: string }) {
  const t = useMessage();
  label ??= t('Value');
  if (column.inputType === 'bool') return <select aria-label={label} value={value} data-autofocus onChange={event => onChange(event.target.value)}><option value="">{t('Select a value')}</option><option value="true">{t('True')}</option><option value="false">{t('False')}</option></select>;
  if (['text', 'varchar', 'bpchar'].includes(column.inputType ?? '')) return <textarea aria-label={label} rows={3} data-autofocus value={value} onChange={event => onChange(event.target.value)} />;
  return <input aria-label={label} data-autofocus value={value} onChange={event => onChange(event.target.value)} spellCheck={false} placeholder={column.dataType} />;
}

function CellEditor({ column, initial, json, onClose, onSave }: { column: TableColumn; initial: string | null; json?: boolean; onClose: () => void; onSave: (value: string | null) => void }) {
  const t = useMessage();
  const [isNull, setNull] = useState(initial === null);
  const [value, setValue] = useState(initial ?? '');
  const [issue, setIssue] = useState('');
  function validate(format = false) {
    const parsed = parseJsonDocument(value);
    if (parsed.issue) { setIssue(jsonIssue(parsed.issue, t)); return false; }
    setIssue(t('Valid JSON'));
    if (format) setValue(parsed.pretty!);
    return true;
  }
  return <TableDialog title={t('Edit {name}').replace('{name}', column.name)} description={column.dataType} onClose={onClose}>
    <form onSubmit={event => {
      event.preventDefault();
      if (isNull) onSave(null);
      else if (json) { if (validate()) onSave(value); }
      else if (initial?.includes('\r\n')) {
        const normalized = value.replace(/\r?\n/g, '\r\n');
        onSave(normalized === initial.replace(/\r?\n/g, '\r\n') ? initial : normalized);
      } else onSave(value);
    }}>
      <div className="table-dialog-content input-stack">{!isNull && (json ? <>
        <textarea aria-label={t('JSON value')} data-autofocus rows={10} spellCheck={false} value={value} onChange={event => { setValue(event.target.value); setIssue(''); }} />
        <div className="json-controls"><button type="button" className="quiet-button" onClick={() => validate()}>{t('Validate JSON')}</button>
          <button type="button" className="quiet-button" onClick={() => validate(true)}>{t('Format JSON')}</button></div>
        {issue && <p role="status">{issue}</p>}
      </> : <ValueInput column={column} value={value} onChange={setValue} />)}
        {column.nullable && <label><input type="checkbox" checked={isNull} onChange={event => setNull(event.target.checked)} /> <span>{t('Set NULL')}</span></label>}</div>
      <footer className="dialog-footer"><button type="button" className="quiet-button" onClick={onClose}>{t('Cancel')}</button><button className="primary-button" disabled={!isNull && column.inputType === 'bool' && !value}>{t('Stage change')}</button></footer>
    </form>
  </TableDialog>;
}

function NewRow({ columns, onClose, onSave }: { columns: TableColumn[]; onClose: () => void; onSave: (values: EditValues) => void }) {
  const t = useMessage();
  const [fields, setFields] = useState<Record<string, { mode: 'value' | 'null'; value: string }>>({});
  return <TableDialog title="Insert row" description="Choose values or leave fields to database defaults." onClose={onClose}>
    <form onSubmit={event => { event.preventDefault(); onSave(Object.fromEntries(Object.entries(fields).map(([key, input]) => [key, input.mode === 'null' ? null : input.value]))); }}>
      <div className="table-dialog-content input-stack">{columns.filter(column => column.editable).map(column => <div className="insert-input" key={column.name}>
        <label>{column.name} <small>{column.dataType}</small><select aria-label={t('{name} input mode').replace('{name}', column.name)} value={fields[column.name]?.mode ?? 'default'} onChange={event => {
          const mode = event.target.value;
          setFields(current => { const next = { ...current }; if (mode === 'default') delete next[column.name]; else next[column.name] = { mode: mode === 'null' ? 'null' : 'value', value: current[column.name]?.value ?? '' }; return next; });
        }}><option value="default">{t(column.hasDefault ? 'Default' : 'Omit')}</option><option value="value">{t('Value')}</option>{column.nullable && <option value="null">NULL</option>}</select></label>
        {fields[column.name]?.mode === 'value' && <ValueInput column={column} label={column.name} value={fields[column.name]?.value ?? ''} onChange={value => setFields(current => ({ ...current, [column.name]: { mode: 'value', value } }))} />}
      </div>)}</div>
      <footer className="dialog-footer"><button type="button" className="quiet-button" onClick={onClose}>{t('Cancel')}</button><button className="primary-button">{t('Stage insert')}</button></footer>
    </form>
  </TableDialog>;
}

export function TableTab({ object, density, onDensity, onDirty, locked, onApplying, engine = 'postgres', referenceFilters, onFollow, onReferenceEnd, pinnedColumns, onPinColumns, onGenerate }: {
  object: ObjectRef; density: Density; onDensity: (density: Density) => void; onDirty: (dirty: boolean) => void;
  locked?: boolean; onApplying?: (busy: boolean) => void; engine?: Engine;
  referenceFilters?: TableBrowseRequest['filters'];
  onFollow?: (target: ObjectRef, filters: TableBrowseRequest['filters']) => void;
  onReferenceEnd?: () => void;
  pinnedColumns?: readonly string[];
  onPinColumns?: (columns: string[]) => void;
  onGenerate?: (object: ObjectRef, row?: Record<string, string | null>) => void;
}) {
  const t = useMessage();
  const id = useId();
  const [request, setRequest] = useState<TableBrowseRequest>(() => ({ object, filters: referenceFilters ?? [], reference: !!referenceFilters, sort: [], cursor: null, pageSize: 100 }));
  const [page, setPage] = useState<TablePage>();
  const foreignKeys = useMemo(() => page && indexForeignKeys(page, engine), [page, engine]);
  const [choice, setChoice] = useState<{ row: number; keys: ReturnType<typeof referencesForCell> }>();
  const [loading, setLoading] = useState(true);
  const [revision, setRevision] = useState(0);
  const [error, setError] = useState('');
  const [report, setReport] = useState<EditReport>();
  const [savedCount, setSavedCount] = useState(0);
  const [saved, setSaved] = useState<{ page: TablePage; request: TableBrowseRequest; revision: number; columns: Map<string, string[]>; at: number }>();
  const pendingSaved = useRef<{ revision: number; request: TableBrowseRequest; columns: Map<string, string[]> } | undefined>(undefined);
  const [changes, setChanges] = useState<PendingEdit[]>([]);
  const [paste, setPaste] = useState<{ plan: PastePlan; page: TablePage; request: TableBrowseRequest; revision: number; changes: PendingEdit[]; pins: string }>();
  const [undo, setUndo] = useState<PendingEdit[]>();
  const [cell, setCell] = useState<{ index: number; column: TableColumn; value: string | null; json?: boolean }>();
  const [insert, setInsert] = useState(false);
  const [review, setReview] = useState(false);
  const [applying, setApplying] = useState(false);
  const [filterColumn, setFilterColumn] = useState('');
  const [filterValue, setFilterValue] = useState('');
  const [filterNull, setFilterNull] = useState(false);
  useEffect(() => {
    let live = true;
    setLoading(true);
    setError('');
    const pending = pendingSaved.current;
    void ipc.browseTable(request).then(result => {
      if (!live) return;
      setPage(result);
      if (pending?.revision === revision && pending.request === request) {
        setSaved({ page: result, request, revision, columns: pending.columns, at: Date.now() });
      } else setSaved(undefined);
      pendingSaved.current = undefined;
    })
      .catch(problem => { if (live) { setPage(undefined); setSaved(undefined); pendingSaved.current = undefined; setError(errorMessage(problem)); } })
      .finally(() => { if (live) setLoading(false); });
    return () => { live = false; };
  }, [request, revision]);

  useEffect(() => {
    if (!saved) return;
    const timer = window.setTimeout(() => setSaved(undefined), Math.max(0, 900 - (Date.now() - saved.at)));
    return () => window.clearTimeout(timer);
  }, [saved]);

  const display = useMemo(() => {
    const rows = page?.rows.map(row => [...row.cells]) ?? [];
    const displayIds = rows.map((_, index) => index);
    const marks = new Map<number, { kind: EditOperation['kind'] | 'saved'; columns: string[]; savedAt?: number }>();
    if (!page) return { rows, marks, displayIds };
    if (!loading && !changes.length && saved?.page === page && saved.request === request && saved.revision === revision) {
      page.rows.forEach((row, index) => {
        const columns = row.identity && saved.columns.get(JSON.stringify(row.identity.originalPk));
        if (columns) marks.set(index, { kind: 'saved', columns, savedAt: saved.at });
      });
    }
    for (const { row, operation } of changes) {
      const values = operation.kind === 'delete' ? {} : operation.values;
      const displayRow = operation.kind === 'insert' ? rows.length : row;
      marks.set(displayRow, { kind: operation.kind, columns: Object.keys(values) });
      if (operation.kind === 'insert') {
        rows.push(page.table.columns.map(column => values[column.name] ?? null));
        displayIds.push(row);
      } else if (operation.kind === 'update') {
        page.table.columns.forEach((column, index) => { if (Object.hasOwn(values, column.name)) rows[row][index] = values[column.name]; });
      }
    }
    return { rows, marks, displayIds };
  }, [page, changes, loading, saved, request, revision]);

  function stage(next: PendingEdit[]) {
    if (next.length > maxTableEdits) {
      setError(t('A batch supports at most 200 row changes.'));
      return;
    }
    setUndo(undefined);
    setSaved(undefined);
    setSavedCount(0);
    setChanges(next);
    onDirty(next.length > 0);
    if (report?.status !== 'unknown' && report?.status !== 'conflict') setReport(undefined);
  }

  function replace(row: number, operation?: EditOperation) {
    const position = changes.findIndex(change => change.row === row);
    if (position < 0) { if (operation) stage([...changes, { row, operation }]); return; }
    stage(operation ? changes.map((change, index) => index === position ? { row, operation } : change) : changes.filter((_, index) => index !== position));
  }

  function discard() {
    stage([]);
    setReview(false);
    setReport(undefined);
    if (report?.status === 'conflict' || report?.status === 'unknown') setRevision(value => value + 1);
  }

  function refresh() {
    if (changes.length && !window.confirm(t('Discard pending table edits and reload data?'))) return;
    if (changes.length) discard();
    setRevision(value => value + 1);
  }

  const mutable = !!page?.editable && !locked && !loading && !applying && report?.status !== 'unknown';

  function previewPaste(input: string | (string | null)[][], visibleRows: number[], visibleColumns: number[], mode: 'update' | 'insert') {
    if (!page || !mutable) return;
    const target = { page, changes, rows: visibleRows.map(row => display.displayIds[row]), columns: visibleColumns, engine, insert: mode === 'insert' };
    const plan = typeof input === 'string' ? planPaste(input, target) : planMatrix(input, target);
    setPaste({ plan, page, request, revision, changes, pins: JSON.stringify(pinnedColumns ?? []) });
  }

  const stalePaste = paste && (page !== paste.page || request !== paste.request || changes !== paste.changes ||
    revision !== paste.revision || paste.pins !== JSON.stringify(pinnedColumns ?? []));

  function acceptPaste() {
    if (!paste || paste.plan.issue || !mutable || stalePaste) return;
    stage(paste.plan.changes);
    setUndo(changes);
    setPaste(undefined);
  }

  const pasteError = paste?.plan.issue && {
    syntax: 'Clipboard data must be a rectangular TSV range.',
    outside: 'The range extends beyond the displayed page or columns.',
    locked: 'The range contains a read-only or binary cell.',
    limit: 'The range exceeds 200 rows, 10,000 cells, or 2 MiB.',
    type: 'A value does not match the column type.',
  }[paste.plan.issue];
  function canEditCell(displayRow: number, index: number) {
    const row = display.displayIds[displayRow];
    const prior = changes.find(change => change.row === row)?.operation;
    return mutable && !!page?.table.columns[index]?.editable && prior?.kind !== 'delete' &&
      (prior?.kind === 'insert' || !!page?.canUpdate && !!page.rows[row]?.identity) && !page?.rows[row]?.binary?.includes(index);
  }

  function editCell(displayRow: number, index: number, json = false) {
    const column = page?.table.columns[index];
    const row = display.displayIds[displayRow];
    const prior = changes.find(change => change.row === row)?.operation;
    if (!mutable || !column?.editable || prior?.kind === 'delete' || (prior?.kind !== 'insert' && !page?.canUpdate)) return;
    if (page?.rows[row]?.binary?.includes(index)) {
      setError(t('Binary values cannot be edited in the grid.'));
      return;
    }
    setError('');
    if (canEditCell(displayRow, index)) setCell({ index: row, column, value: display.rows[displayRow][index],
      json: json || /^jsonb?$/i.test(column.dataType) });
  }

  function saveCell(value: string | null) {
    if (!page || !cell || !mutable) return;
    const prior = changes.find(change => change.row === cell.index)?.operation;
    const values = { ...(!prior || prior.kind === 'delete' ? {} : prior.values), [cell.column.name]: value };
    if (prior?.kind === 'insert') replace(cell.index, { kind: 'insert', values });
    else {
      const original = page.rows[cell.index];
      if (original.cells[page.table.columns.indexOf(cell.column)] === value) delete values[cell.column.name];
      if (original.identity) replace(cell.index, Object.keys(values).length ? { kind: 'update', identity: original.identity, values } : undefined);
    }
    setCell(undefined);
  }

  function stageDelete(displayRow: number) {
    if (!mutable || !page) return;
    const row = display.displayIds[displayRow];
    const prior = changes.find(change => change.row === row)?.operation;
    if (prior?.kind === 'insert' || prior?.kind === 'delete') { replace(row); return; }
    const identity = page.rows[row]?.identity;
    if (identity && page.canDelete) replace(row, { kind: 'delete', identity });
  }

  async function apply() {
    if (!page || !mutable || !changes.length) return;
    setSavedCount(0);
    setSaved(undefined);
    setApplying(true);
    onApplying?.(true);
    try {
      const outcome = await ipc.applyTableEdits({ table: page.table, operations: changes.map(change => change.operation) });
      setReport(outcome);
      if (outcome.status === 'committed') {
        const columns = new Map<string, string[]>();
        for (const { operation } of changes) {
          if (operation.kind !== 'update') continue;
          const names = Object.keys(operation.values);
          if (names.some(name => page.table.primaryKey.includes(name))) continue;
          columns.set(JSON.stringify(operation.identity.originalPk), names);
        }
        pendingSaved.current = { request, revision: revision + 1, columns };
        discard();
        setSavedCount(changes.length);
        setLoading(true);
        setRevision(revision + 1);
      }
    } catch (problem) {
      setReport({ status: 'unknown', operationIndex: null, error: { code: 'edit_ipc', message: `${errorMessage(problem)} Verify the database before retrying.`, retryable: false } });
    } finally { setApplying(false); onApplying?.(false); }
  }

  const columns = page?.table.columns ?? [];
  function referenceAt(row: number, column: number) {
    if (!onFollow || !foreignKeys?.has(column) || loading || applying) return;
    const keys = referencesForCell(foreignKeys, display.rows[row], column);
    if (!keys.length) return;
    return {
      label: keys.length === 1 ? t('Open referenced row in {table}').replace('{table}', keys[0].label) : t('Choose a referenced row'),
      open: () => {
        if (keys.length === 1) onFollow(keys[0].target, filtersForKey(keys[0], display.rows[row]));
        else setChoice({ row, keys });
      },
    };
  }
  function applyFilters(filters: TableBrowseRequest['filters']) {
    setRequest(current => ({ ...current, cursor: null, reference: false, filters }));
    if (request.reference) onReferenceEnd?.();
  }
  const binary = useMemo(() => page?.rows.flatMap((row, index) => (row.binary ?? []).map((column): BinaryCell => [index, column])), [page]);
  const masked = useMemo(() => page?.rows.flatMap((row, index) => (row.masked ?? []).map((column): BinaryCell => [index, column])), [page]);
  const selectedSort = request.sort[0];
  const allowNavigate = !loading && !changes.length;
  const columnRules: ColumnRuleMap = Object.fromEntries((request.columnRules ?? []).flatMap(group => {
    const index = columns.findIndex(column => column.name === group.column);
    return index < 0 ? [] : [[index, group.rules]];
  }));
  function applyColumnRules(next: ColumnRuleMap) {
    if (!allowNavigate) return;
    const groups = Object.entries(next).flatMap(([id, rules]) => {
      const column = columns[Number(id)];
      return column?.inputType && rules.length ? [{ column: column.name, rules }] : [];
    });
    setRequest(current => ({ ...current, columnRules: groups, cursor: null }));
  }
  const updateSort = (sort: SortOrder) => {
    if (allowNavigate) setRequest(current => ({ ...current, cursor: null, sort: [{ column: columns[sort.column].name, descending: !sort.ascending }] }));
  };
  return <section className="table-tab" aria-label={t('Data for {name}').replace('{name}', object.name)}>
    <header className="table-tab-header"><Table2 size={20} /><div><span className="table-schema">{object.database} / {object.schema}</span><h2>{object.name}</h2></div>
      <div className="table-tab-buttons"><button className="quiet-button" disabled={loading || applying} onClick={refresh}><RefreshCw size={14} /> {t('Reload')}</button>
        <button className="quiet-button" disabled={!mutable || !page?.canInsert} onClick={() => setInsert(true)}><Plus size={15} /> {t('Insert row')}</button>
        <button className="primary-button" disabled={!changes.length || applying} onClick={() => setReview(true)}>{t(changes.length === 0 ? 'Review changes' : changes.length === 1 ? 'Review 1 change' : 'Review {count} changes').replace('{count}', String(changes.length))}</button></div>
    </header>
    <form className="table-filter" onSubmit={event => { event.preventDefault(); if (allowNavigate && filterColumn) applyFilters([{ column: filterColumn, value: filterNull ? null : filterValue }]); }}>
      <Filter size={15} /><select aria-label={t('Filter column')} value={filterColumn} onChange={event => setFilterColumn(event.target.value)} disabled={!allowNavigate}><option value="">{t('Filter on server')}</option>{columns.filter(column => column.inputType).map(column => <option key={column.name}>{column.name}</option>)}</select>
      <input aria-label={t('Filter value')} disabled={!allowNavigate || !filterColumn || filterNull} placeholder={t('Equals')} value={filterValue} onChange={event => setFilterValue(event.target.value)} />
      <label><input type="checkbox" checked={filterNull} disabled={!allowNavigate || !filterColumn} onChange={event => setFilterNull(event.target.checked)} /> NULL</label>
      <button className="quiet-button" disabled={!allowNavigate || !filterColumn}>{t('Filter')}</button>
      {request.reference && request.filters.map(({ column, value }) => <code className="reference-filter" key={column} title={`${column} = ${value}`}>{column} = {value === '' ? "''" : value}</code>)}
      {request.filters.length > 0 && <button className="quiet-button" type="button" disabled={!allowNavigate} onClick={() => applyFilters([])}>{t('Clear filter')}</button>}
      {!page && !!request.columnRules?.length && <button className="quiet-button" type="button" disabled={!allowNavigate}
        onClick={() => applyColumnRules({})}>{t('Clear column filters')}</button>}
    </form>
    {error && <p className="table-banner notice-error" role="alert">{error}</p>}
    {(locked || page?.readOnlyReason) && <p className="table-banner"><Shield size={14} />{t(locked ? 'Grid edits are disabled for this connection.' : page?.readOnlyReason ?? '')}</p>}
    <div role="status" className={savedCount ? 'table-banner' : 'sr-only'}>{savedCount > 0 && t(savedCount === 1 ? 'Saved 1 change' : 'Saved {count} changes').replace('{count}', String(savedCount))}</div>
    {loading && <p className="table-banner" role="status">{t('Loading table page…')}</p>}
    {page && <ResultGrid binary={binary} masked={masked} maskedColumns={page.maskedColumns} key={`${revision}:${request.cursor}:${selectedSort?.column}:${selectedSort?.descending}:${JSON.stringify(request.filters)}`} rows={display.rows} columns={columns.map(column => column.name)} truncated={false} running={loading} density={density} onDensity={onDensity}
      insertDefaults={{ engine, schema: object.schema ?? undefined, table: object.name }}
      formatScope={{ profileId: object.connectionId, source: JSON.stringify([object.database, object.schema, object.kind, object.name]) }}
      table={{ id, marks: display.marks, onSort: updateSort, onEdit: editCell, onEditJson: (row, column) => editCell(row, column, true), canEdit: canEditCell, onDelete: stageDelete, referenceAt, reference: request.reference,
        columnTypes: columns.map(column => column.dataType),
        columnRules, onColumnRules: allowNavigate ? applyColumnRules : undefined,
        filterableColumns: columns.flatMap((column, index) => column.inputType ? [index] : []),
        original: (row, column) => page.rows[display.displayIds[row]]?.cells[column],
        onGenerate: onGenerate && object.kind === 'table' ? row => {
          const source = page.rows[display.displayIds[row]];
          const keys = page.table.primaryKey;
          const values = source && keys.every(key => {
            const index = columns.findIndex(column => column.name === key);
            return index >= 0 && !source.binary?.includes(index) && !source.masked?.includes(index);
          }) ? Object.fromEntries(keys.map(key => [key, source.cells[columns.findIndex(column => column.name === key)]])) : undefined;
          onGenerate(object, values);
        } : undefined,
        onPaste: mutable ? previewPaste : undefined, canInsert: page.canInsert,
        onUndo: undo && mutable ? () => stage(undo) : undefined,
        pinnedColumns, onPinColumns,
        sort: selectedSort ? { column: columns.findIndex(column => column.name === selectedSort.column), ascending: !selectedSort.descending } : undefined }} />}
    <footer className="table-paging"><span aria-live="polite">{t('Page {number}').replace('{number}', String(Math.floor((request.cursor ?? 0) / request.pageSize) + 1))}{changes.length > 0 && ` · ${t('Review or discard changes before navigating')}`}</span>
      <div><button className="icon-button" aria-label={t('Previous page')} disabled={!allowNavigate || !request.cursor} onClick={() => setRequest(current => ({ ...current, cursor: Math.max(0, (current.cursor ?? 0) - current.pageSize) }))}><ChevronLeft size={17} /></button>
      <button className="icon-button" aria-label={t('Next page')} disabled={!allowNavigate || page?.nextCursor == null} onClick={() => setRequest(current => ({ ...current, cursor: page?.nextCursor ?? null }))}><ChevronRight size={17} /></button></div>
    </footer>
    {choice && <TableDialog title="Choose a referenced row" icon={<ArrowUpRight size={18} />} onClose={() => setChoice(undefined)}>
      <div className="table-dialog-content input-stack">{choice.keys.map((key, index) =>
        <button key={key.name} className="quiet-button" data-autofocus={index === 0 || undefined} onClick={() => {
          setChoice(undefined);
          onFollow?.(key.target, filtersForKey(key, display.rows[choice.row]));
        }}>{key.name} → {key.label}</button>)}</div>
    </TableDialog>}
    {cell && <CellEditor column={cell.column} initial={cell.value} json={cell.json} onClose={() => setCell(undefined)} onSave={saveCell} />}
    {paste && <TableDialog title="Review pasted cells" onClose={() => setPaste(undefined)}>
      <div className="table-dialog-content">
        <p>{t('{rows} rows × {columns} columns').replace('{rows}', String(paste.plan.height)).replace('{columns}', String(paste.plan.width))}</p>
        {pasteError && <p className="notice-error" role="alert">{t(pasteError)} {paste.plan.at && t('Row {row}, column {column}').replace('{row}', String(paste.plan.at.row + 1)).replace('{column}', String(paste.plan.at.column + 1))}</p>}
        {stalePaste && <p role="alert">{t('The grid changed. Start the range edit again.')}</p>}
        {!pasteError && !stalePaste && <p>{t('The changes will be added to your pending edits.')}</p>}
      </div>
      <footer className="dialog-footer"><button type="button" className="quiet-button" data-autofocus onClick={() => setPaste(undefined)}>{t('Cancel')}</button>
        <button type="button" className="primary-button" disabled={!!pasteError || !mutable || stalePaste} onClick={acceptPaste}>{t('Stage range')}</button></footer>
    </TableDialog>}
    {insert && <NewRow columns={columns} onClose={() => setInsert(false)} onSave={values => { replace(Math.min(0, ...changes.map(change => change.row)) - 1, { kind: 'insert', values }); setInsert(false); }} />}
    {review && page && <EditDiff page={page} changes={changes} report={report} applying={applying} onClose={() => setReview(false)} onApply={() => void apply()} onDiscard={discard} />}
  </section>;
}
