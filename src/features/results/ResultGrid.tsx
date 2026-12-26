import { useVirtualizer } from '@tanstack/react-virtual';
import { ArrowDown, ArrowUp, Columns3, Copy, Download, PanelRight, Search, X } from 'lucide-react';
import { useDeferredValue, useEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import { useMessage } from '../../app/strings';
import * as ipc from '../../ipc/client';
import { errorMessage, type ExportSpec, type Row } from '../../ipc/contracts';
import { CellInspector } from './CellInspector';
import { bounds, orderedRows, rowHeights, toTsv, type Density, type GridPoint, type GridSelection, type SortOrder } from './gridModel';
import './grid.css';

const rowNumberWidth = 48;
const headerHeight = 32;
const home: GridSelection = { anchor: { row: 0, column: 0 }, active: { row: 0, column: 0 } };
const numberText = /^-?\d+(?:\.\d+)?$/;

interface Props {
  rows: Row[]; columns: string[]; runId?: string; firstBatchSentAt?: number; truncated: boolean; running: boolean;
  density: Density; onDensity: (density: Density) => void;
  resultIndex?: number;
  table?: { id: string; sort?: SortOrder; onSort: (sort: SortOrder) => void; onEdit: (row: number, column: number) => void;
    onDelete: (row: number) => void; marks: ReadonlyMap<number, { kind: 'insert' | 'update' | 'delete'; columns: string[] }> };
}

function displayCell(value: string | null) { return value == null ? 'NULL' : value === '' ? "''" : value.length > 1000 ? `${value.slice(0, 1000)}…` : value; }

export function ResultGrid({ rows, columns, runId, firstBatchSentAt, truncated, running, density, onDensity, resultIndex = 0, table }: Props) {
  const t = useMessage();
  const scroll = useRef<HTMLDivElement>(null);
  const [filter, setFilter] = useState('');
  const deferred = useDeferredValue(filter);
  const [sort, setSort] = useState<SortOrder>();
  const [hidden, setHidden] = useState<number[]>([]);
  const [columnsOpen, setColumnsOpen] = useState(false);
  const [inspect, setInspect] = useState(false);
  const [selection, setSelection] = useState<GridSelection>(home);
  const [exportDraft, setExportDraft] = useState<ExportSpec>();
  const [exporting, setExporting] = useState(false);
  const [notice, setNotice] = useState('');
  const [error, setError] = useState('');
  const visibleColumns = useMemo(() => columns.map((_, index) => index).filter(index => !hidden.includes(index)), [columns, hidden]);
  const serverMode = !!table;
  const displaySort = table?.sort ?? sort;
  const rowIds = useMemo(() => serverMode ? rows.map((_, index) => index) : orderedRows(rows, deferred, sort, visibleColumns), [rows, deferred, sort, visibleColumns, serverMode]);
  const width = (index: number) => Math.max(140, Math.min(260, (columns[visibleColumns[index]]?.length ?? 0) * 8 + 45));
  const columnSize = visibleColumns.reduce((sum, _, index) => sum + width(index), rowNumberWidth);
  const vertical = useVirtualizer({ count: rowIds.length, getScrollElement: () => scroll.current,
    estimateSize: () => rowHeights[density], overscan: 8, paddingStart: headerHeight, scrollPaddingStart: headerHeight,
    initialRect: { width: 800, height: 230 } });
  const horizontal = useVirtualizer({ count: visibleColumns.length, getScrollElement: () => scroll.current,
    horizontal: true, estimateSize: width, overscan: 3, paddingStart: rowNumberWidth, scrollPaddingStart: rowNumberWidth,
    initialRect: { width: 800, height: 230 } });
  useEffect(() => { vertical.measure(); }, [density, vertical]);
  useEffect(() => { horizontal.measure(); }, [visibleColumns, horizontal]);
  const rowItems = vertical.getVirtualItems();
  const columnItems = horizontal.getVirtualItems();
  const didRenderRows = rowItems.length > 0 && columnItems.length > 0;
  useEffect(() => {
    if (!didRenderRows || firstBatchSentAt === undefined || !runId) return;
    let next = 0;
    const frame = window.requestAnimationFrame(() => {
      next = window.requestAnimationFrame(() => {
        performance.clearMarks('rowquill.firstRowPaint');
        performance.mark('rowquill.firstRowPaint', { detail: { runId, elapsedMs: performance.timeOrigin + performance.now() - firstBatchSentAt } });
      });
    });
    return () => { window.cancelAnimationFrame(frame); if (next) window.cancelAnimationFrame(next); };
  }, [didRenderRows, firstBatchSentAt, runId]);
  const clamp = (point: GridPoint) => ({ row: Math.min(Math.max(0, point.row), Math.max(0, rowIds.length - 1)),
    column: Math.min(Math.max(0, point.column), Math.max(0, visibleColumns.length - 1)) });
  const active = clamp(selection.active);
  const selected = bounds({ anchor: clamp(selection.anchor), active });
  const rowId = rowIds[active.row];
  const columnId = visibleColumns[active.column];
  const value = rows[rowId]?.[columnId] ?? null;
  const cellId = (row: number, column: number) => `cell-${table?.id ?? runId ?? 'preview'}-${row}-${column}`;
  const visibleActive = rowItems.some(item => item.index === active.row) && columnItems.some(item => item.index === active.column);

  function choose(point: GridPoint, extend: boolean, reveal: boolean) {
    const next = clamp(point);
    setSelection({ anchor: extend ? clamp(selection.anchor) : next, active: next });
    if (reveal) { vertical.scrollToIndex(next.row); horizontal.scrollToIndex(next.column); }
  }

  function copyText(text: string) {
    void navigator.clipboard.writeText(text).then(() => { setError(''); setNotice('Copied to clipboard'); }).catch(problem => setError(errorMessage(problem)));
  }

  function copy(withHeaders = false) {
    if (!rows.length) return;
    copyText(toTsv(rows, columns, rowIds.slice(selected.top, selected.bottom + 1), visibleColumns.slice(selected.left, selected.right + 1), withHeaders));
  }

  function keyDown(event: KeyboardEvent<HTMLDivElement>) {
    if (!rowIds.length || !visibleColumns.length) return;
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'c' && !window.getSelection()?.toString()) {
      event.preventDefault(); copy(event.shiftKey); return;
    }
    if (event.key === 'Enter') { event.preventDefault(); setInspect(value => !value); return; }
    if (table && !event.nativeEvent.isComposing && (event.key === 'F2' || event.key === 'Delete')) {
      event.preventDefault();
      if (event.key === 'F2') table.onEdit(rowId, columnId);
      else table.onDelete(rowId);
      return;
    }
    if (event.key === 'Escape' && inspect) { event.preventDefault(); setInspect(false); return; }
    const page = Math.max(1, Math.floor((scroll.current?.clientHeight ?? 200) / rowHeights[density]) - 1);
    const next: GridPoint = { ...active };
    switch (event.key) {
      case 'ArrowUp': next.row -= 1; break;
      case 'ArrowDown': next.row += 1; break;
      case 'ArrowRight': next.column += 1; break;
      case 'ArrowLeft': next.column -= 1; break;
      case 'PageUp': next.row -= page; break;
      case 'PageDown': next.row += page; break;
      case 'Home': next.column = 0; if (event.ctrlKey) next.row = 0; break;
      case 'End': next.column = visibleColumns.length - 1; if (event.ctrlKey) next.row = rowIds.length - 1; break;
      default: return;
    }
    event.preventDefault(); choose(next, event.shiftKey, true);
  }

  function beginExport() {
    if (!runId) return;
    setExportDraft({ runId, resultIndex, rowIds, columnIds: visibleColumns, neutralizeFormulas: true, nullMarker: 'NULL' });
  }

  async function exportCsv() {
    if (!exportDraft) return;
    setExporting(true); setError('');
    try { const report = await ipc.exportResult(exportDraft); if (report) { setNotice(`${report.rows.toLocaleString()} ${report.rows === 1 ? 'row' : 'rows'} exported`); setExportDraft(undefined); } }
    catch (problem) { setError(errorMessage(problem)); }
    finally { setExporting(false); }
  }

  return <div className="result-grid">
    <div className="grid-tools">
      {!table && <label className="grid-filter"><Search size={14} /><input aria-label="Filter loaded rows" placeholder="Filter loaded rows" value={filter} onChange={event => { setFilter(event.target.value); setSelection(home); }} /></label>}
      <select aria-label={t('Row density')} value={density} onChange={event => onDensity(event.target.value as Density)}><option value="compact">{t('Compact')}</option><option value="normal">{t('Normal')}</option><option value="comfortable">{t('Comfortable')}</option></select>
      <div className="grid-column-tools"><button className="icon-button" aria-label="Visible columns" aria-expanded={columnsOpen} onClick={() => setColumnsOpen(value => !value)}><Columns3 size={16} /></button>
        {columnsOpen && <div className="grid-columns" role="group" aria-label="Visible columns" onKeyDown={event => { if (event.key === 'Escape') setColumnsOpen(false); }}>
          {columns.map((name, index) => <label key={index}><input type="checkbox" aria-label={`${name || 'Column'} ${index + 1}`} checked={!hidden.includes(index)} disabled={visibleColumns.length === 1 && !hidden.includes(index)} onChange={() => { setSelection(home); setHidden(current => current.includes(index) ? current.filter(item => item !== index) : [...current, index]); if (sort?.column === index) setSort(undefined); }} />{name || `Column ${index + 1}`}</label>)}
        </div>}
      </div>
      <div className="grid-actions"><button className="icon-button" aria-label={t('Copy selection')} title={`${t('Copy selection')} (Ctrl+C)`} disabled={!rowIds.length} onClick={() => copy()}><Copy size={15} /></button><button className="icon-button" aria-label={t('Inspect cell')} title={`${t('Inspect cell')} (Enter)`} aria-pressed={inspect} disabled={!rowIds.length} onClick={() => setInspect(value => !value)}><PanelRight size={16} /></button>{!table && <button className="quiet-button" disabled={running || !runId} onClick={beginExport}><Download size={14} /> {t('Export CSV')}</button>}</div>
    </div>
    <div className="grid-body">
      <div className="grid-viewport" ref={scroll} role="grid" aria-label={t(table ? 'Table data grid' : 'Query result grid')} aria-rowcount={rowIds.length + 1} aria-colcount={visibleColumns.length + 1} aria-activedescendant={visibleActive ? cellId(active.row, active.column) : undefined} tabIndex={0} onKeyDown={keyDown}>
        <div className="grid-canvas" style={{ width: Math.max(columnSize, horizontal.getTotalSize()), height: Math.max(headerHeight, vertical.getTotalSize()) }}>
          <div className="grid-header" role="row" aria-rowindex={1}>
            <div className="grid-number" role="columnheader" style={{ width: rowNumberWidth }}>#</div>
            {columnItems.map(item => { const id = visibleColumns[item.index]; return <button type="button" className="grid-column" role="columnheader" key={id} aria-colindex={item.index + 2} aria-sort={displaySort?.column === id ? (displaySort.ascending ? 'ascending' : 'descending') : 'none'}
              style={{ left: item.start, width: item.size }} title={`${columns[id]} · ${table ? 'sort on server' : 'sort loaded rows'}`} onClick={() => {
                const next = { column: id, ascending: displaySort?.column !== id || !displaySort.ascending };
                if (table) table.onSort(next); else setSort(next);
                setSelection(home); vertical.scrollToOffset(0);
              }}>
              <span>{columns[id] || '(unnamed)'}</span>{displaySort?.column === id && (displaySort.ascending ? <ArrowUp size={12} /> : <ArrowDown size={12} />)}
            </button>; })}
          </div>
          {rowItems.map(item => <div className="grid-row" role="row" key={rowIds[item.index]} aria-rowindex={item.index + 2} style={{ transform: `translateY(${item.start}px)`, height: item.size }}>
            <div className="grid-number" role="rowheader" style={{ width: rowNumberWidth }}>{item.index + 1}{table?.marks.get(rowIds[item.index]) && <span className="table-mark" title={table.marks.get(rowIds[item.index])!.kind}>●</span>}</div>
            {columnItems.map(column => {
              const value = rows[rowIds[item.index]]?.[visibleColumns[column.index]] ?? null;
              const chosen = item.index >= selected.top && item.index <= selected.bottom && column.index >= selected.left && column.index <= selected.right;
              const mark = table?.marks.get(rowIds[item.index]);
              const pending = mark && (mark.kind !== 'update' || mark.columns.includes(columns[visibleColumns[column.index]])) ? mark.kind : undefined;
              return <div className={`grid-cell${chosen ? ' grid-selected' : ''}${item.index === active.row && column.index === active.column ? ' grid-active' : ''}${value == null || value === '' ? ' null-cell' : numberText.test(value) ? ' numeric-cell' : ''}`} key={column.key} role="gridcell" data-edit={pending} id={cellId(item.index, column.index)} aria-colindex={column.index + 2} aria-selected={chosen} style={{ left: column.start, width: column.size }} onClick={event => { scroll.current?.focus({ preventScroll: true }); choose({ row: item.index, column: column.index }, event.shiftKey, false); }} onDoubleClick={() => table ? table.onEdit(rowIds[item.index], visibleColumns[column.index]) : setInspect(true)}>{displayCell(value)}</div>;
            })}
          </div>)}
        </div>
        {!rowIds.length && <p className="table-no-rows">{running ? 'Waiting for rows…' : filter ? 'No loaded rows match this filter.' : 'No rows returned.'}</p>}
      </div>
      {inspect && rowId !== undefined && <CellInspector value={value} title={columns[columnId]} row={active.row + 1} close={() => { setInspect(false); scroll.current?.focus(); }} copy={() => copyText(value ?? 'NULL')} />}
    </div>
    <div className="grid-footer"><span>{rowIds.length.toLocaleString()} {t('shown')} · {rows.length.toLocaleString()} {t('loaded')} {truncated && `· ${t('Truncated')}`}</span><span aria-live="polite">{notice || t(table ? 'Arrows to move · F2 to edit · Delete to stage removal' : 'Arrows to move · Shift to extend · Enter to inspect')}</span></div>
    {error && !exportDraft && <p className="grid-error notice-error" role="alert">{error}</p>}
    {exportDraft && <div className="modal-backdrop"><dialog open className="connection-dialog export-dialog" aria-label="Export CSV" onKeyDown={event => { if (event.key === 'Escape' && !exporting) setExportDraft(undefined); }}>
      <header className="dialog-header"><span className="section-icon"><Download size={19} /></span><div><h2>Export CSV</h2><p>{exportDraft.rowIds.length.toLocaleString()} {exportDraft.rowIds.length === 1 ? 'row' : 'rows'} shown · {exportDraft.columnIds.length} columns</p></div><button className="icon-button" aria-label="Close CSV export" disabled={exporting} onClick={() => setExportDraft(undefined)}><X size={16} /></button></header>
      <div className="export-fields">{truncated && <p className="notice-warning">Only loaded preview rows are included.</p>}
        <label><input type="checkbox" autoFocus checked={exportDraft.neutralizeFormulas} onChange={event => setExportDraft({ ...exportDraft, neutralizeFormulas: event.target.checked })} /> Neutralize spreadsheet formulas</label>
        <label>NULL marker <input maxLength={64} value={exportDraft.nullMarker} onChange={event => setExportDraft({ ...exportDraft, nullMarker: event.target.value })} /></label>
        <small>NULL is written as <code>{JSON.stringify(exportDraft.nullMarker)}</code>. Empty strings remain empty.</small>
        {error && <p role="alert" className="notice-error">{error}</p>}
      </div><footer className="dialog-footer"><button className="quiet-button" disabled={exporting} onClick={() => setExportDraft(undefined)}>Cancel</button><button className="primary-button" disabled={exporting} onClick={() => void exportCsv()}>{exporting ? 'Saving…' : 'Choose file…'}</button></footer>
    </dialog></div>}
  </div>;
}
