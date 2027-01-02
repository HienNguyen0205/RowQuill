import { defaultRangeExtractor, useVirtualizer } from '@tanstack/react-virtual';
import { ArrowDown, ArrowUp, ArrowUpRight, ChevronDown, Columns3, Copy, Download, PanelRight, Search } from 'lucide-react';
import { useDeferredValue, useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import { useMessage } from '../../app/strings';
import { primaryShortcut, shortcutLabel } from '../../app/actions';
import * as ipc from '../../ipc/client';
import { errorMessage, type BinaryCell, type Engine, type Row } from '../../ipc/contracts';
import { Menu } from '../../app/Menu';
import { CellInspector } from './CellInspector';
import { TableDialog } from '../table/EditDiff';
import { RecordView } from '../table/RecordView';
import { bounds, numberText, orderedRows, rowHeights, toTsv, type Density, type GridPoint, type GridSelection, type SortOrder, type VisibleSlice } from './gridModel';
import { summarize } from './statistics';
import { formatCells, resultFormatLabels, type InsertTarget, type TextResultFormat } from './resultFormats';
import './grid.css';

const rowNumberWidth = 48;
const headerHeight = 32;
const home: GridSelection = { anchor: { row: 0, column: 0 }, active: { row: 0, column: 0 } };

interface Props {
  rows: Row[]; columns: string[]; runId?: string; firstBatchSentAt?: number; truncated: boolean; running: boolean;
  density: Density; onDensity: (density: Density) => void;
  resultIndex?: number;
  entrances?: Map<string, number>;
  insertDefaults?: Partial<InsertTarget>;
  binary?: BinaryCell[];
  masked?: BinaryCell[];
  maskedColumns?: readonly number[];
  table?: { id: string; sort?: SortOrder; onSort: (sort: SortOrder) => void; onEdit: (row: number, column: number) => void;
    onEditJson?: (row: number, column: number) => void;
    canEdit?: (row: number, column: number) => boolean;
    original?: (row: number, column: number) => string | null | undefined;
    columnTypes?: readonly string[];
    onPaste?: (text: string | (string | null)[][], rows: number[], columns: number[], mode: 'update' | 'insert') => void;
    canInsert?: boolean; onUndo?: () => void;
    onGenerate?: (row: number) => void;
    pinnedColumns?: readonly string[]; onPinColumns?: (columns: string[]) => void;
    reference?: boolean; referenceAt: (row: number, column: number) => { label: string; open: () => void } | undefined;
    onDelete: (row: number) => void; marks: ReadonlyMap<number, { kind: 'insert' | 'update' | 'delete' | 'saved'; columns: string[]; savedAt?: number }> };
}

interface GridSelectionIds { rowIds: number[]; columnIds: number[] }
interface TransferDraft extends GridSelectionIds {
  action: 'copy' | 'save';
  format: TextResultFormat | 'csv';
  target: InsertTarget;
  neutralizeFormulas: boolean;
  utf8Bom: boolean;
  nullMarker: string;
}

function displayCell(value: string | null) { return value == null ? 'NULL' : value === '' ? "''" : value.length > 1000 ? `${value.slice(0, 1000)}…` : value; }

export function ResultGrid({ rows, columns, runId, firstBatchSentAt, truncated, running, density, onDensity, resultIndex = 0, table, entrances, insertDefaults, binary, masked, maskedColumns }: Props) {
  const t = useMessage();
  const scroll = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (table?.reference && document.activeElement === document.body) scroll.current?.focus({ preventScroll: true });
  }, [table?.reference]);
  const [filter, setFilter] = useState('');
  const deferred = useDeferredValue(filter);
  const [sort, setSort] = useState<SortOrder>();
  const [hidden, setHidden] = useState<number[]>([]);
  const [columnsOpen, setColumnsOpen] = useState(false);
  const [inspect, setInspect] = useState(false);
  const [record, setRecord] = useState(false);
  const [recordColumn, setRecordColumn] = useState<number>();
  const [recordRow, setRecordRow] = useState<number>();
  const [insertText, setInsertText] = useState<string>();
  const fillStart = useRef<{ bounds: ReturnType<typeof bounds>; end: GridPoint }>(undefined);
  const [selection, setSelection] = useState<GridSelection>(home);
  const [transfer, setTransfer] = useState<TransferDraft>();
  const [transferring, setTransferring] = useState(false);
  const [notice, setNotice] = useState('');
  const [error, setError] = useState('');
  const pinned = useMemo(() => (table?.pinnedColumns ?? []).map(name => columns.indexOf(name)).filter(id => id >= 0 && !hidden.includes(id)), [columns, hidden, table?.pinnedColumns]);
  const visibleColumns = useMemo(() => [...pinned, ...columns.map((_, index) => index).filter(index => !hidden.includes(index) && !pinned.includes(index))], [columns, hidden, pinned]);
  const serverMode = !!table;
  const maskedCells = useMemo(() => new Set(masked?.map(([row, column]) => `${row}:${column}`)), [masked]);
  const maskedColumnIds = useMemo(() => new Set([...maskedColumns ?? [], ...masked?.map(([, column]) => column) ?? []]), [masked, maskedColumns]);
  const displaySort = table?.sort ?? sort;
  const rowIds = useMemo(() => serverMode ? rows.map((_, index) => index) : orderedRows(rows, deferred, sort && !maskedColumnIds.has(sort.column) ? sort : undefined, visibleColumns, (row, column) => maskedCells.has(`${row}:${column}`)), [rows, deferred, sort, visibleColumns, serverMode, maskedCells, maskedColumnIds]);
  const width = (index: number) => index < pinned.length ? 140 :
    Math.max(140, Math.min(260, (columns[visibleColumns[index]]?.length ?? 0) * 8 + 45));
  const columnSize = visibleColumns.reduce((sum, _, index) => sum + width(index), rowNumberWidth);
  const vertical = useVirtualizer({ count: rowIds.length, getScrollElement: () => scroll.current,
    estimateSize: () => rowHeights[density], overscan: 8, paddingStart: headerHeight, scrollPaddingStart: headerHeight,
    initialRect: { width: 800, height: 230 } });
  const horizontal = useVirtualizer({ count: visibleColumns.length, getScrollElement: () => scroll.current,
    horizontal: true, estimateSize: width, overscan: 3, paddingStart: rowNumberWidth,
    scrollPaddingStart: rowNumberWidth + pinned.reduce((sum, _, index) => sum + width(index), 0),
    rangeExtractor: range => [...new Set([...pinned.map((_, index) => index), ...defaultRangeExtractor(range)])].sort((a, b) => a - b),
    initialRect: { width: 800, height: 230 } });
  useEffect(() => { vertical.measure(); }, [density, vertical]);
  useEffect(() => { horizontal.measure(); }, [visibleColumns, pinned.length, horizontal]);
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
  const rowAnimations = useRef(new Set<Animation>());
  const mountedResult = useRef<string | undefined>(undefined);
  useLayoutEffect(() => {
    const media = window.matchMedia?.('(prefers-reduced-motion: reduce)');
    const cancel = () => {
      for (const animation of rowAnimations.current) animation.cancel();
      rowAnimations.current.clear();
    };
    const onChange = (event: MediaQueryListEvent) => { if (event.matches) cancel(); };
    media?.addEventListener('change', onChange);
    return () => { media?.removeEventListener('change', onChange); cancel(); };
  }, []);

  useLayoutEffect(() => {
    if (!entrances || !runId || serverMode) return;
    const key = `${runId}:${resultIndex}`;
    const returning = mountedResult.current !== key && entrances.has(key);
    mountedResult.current = key;
    const from = entrances.get(key) ?? 0;
    const to = Math.min(rows.length, 12);
    if (to <= from) return;
    entrances.set(key, to);
    if (returning || window.matchMedia?.('(prefers-reduced-motion: reduce)').matches) return;
    for (const item of rowItems) {
      const index = rowIds[item.index];
      if (index < from || index >= to) continue;
      const layer = scroll.current?.querySelector(`[data-source-row="${index}"] .row-ink`);
      const animation = layer?.animate?.(
        [{ transform: 'scaleX(0)', opacity: .55 }, { transform: 'scaleX(1)', opacity: 0 }],
        { duration: 190, delay: (index - from) * 8, easing: 'cubic-bezier(.2,.8,.2,1)' },
      );
      if (!animation) continue;
      rowAnimations.current.add(animation);
      const remove = () => rowAnimations.current.delete(animation);
      void animation.finished.then(remove, remove);
    }
  }, [entrances, runId, resultIndex, serverMode, rows.length, rowIds, rowItems]);

  useEffect(() => {
    if (firstBatchSentAt === undefined || !runId || resultIndex !== 0) return;
    const emittedAt = firstBatchSentAt;
    const name = 'rowquill.firstRowReadable';
    if (performance.getEntriesByName(name).some(entry => (entry as PerformanceMark).detail?.runId === runId)) return;
    const deadline = performance.now() + 1000;
    let frame = requestAnimationFrame(check);
    function check() {
      const viewport = scroll.current;
      const row = viewport?.querySelector<HTMLElement>('[data-source-row="0"]');
      if (viewport && row) {
        const visibleWidth = viewport.clientWidth + viewport.scrollLeft;
        const visibleLeft = viewport.scrollLeft + rowNumberWidth;
        const headers = Array.from(viewport.querySelectorAll<HTMLElement>('.grid-column'))
          .filter(column => column.offsetLeft < visibleWidth && column.offsetLeft + column.offsetWidth > visibleLeft);
        const cellsReady = getComputedStyle(row).clipPath === 'none' && getComputedStyle(row).opacity === '1'
          && headers.length > 0 && headers.every(header => {
            const cell = row.querySelector<HTMLElement>(`[aria-colindex="${header.getAttribute('aria-colindex')}"]`);
            if (!cell || !cell.offsetWidth || !cell.offsetHeight) return false;
            const style = getComputedStyle(cell);
            return style.clipPath === 'none' && style.opacity === '1' && style.visibility === 'visible';
          });
        if (cellsReady) {
          frame = requestAnimationFrame(() => {
            performance.clearMarks(name);
            performance.mark(name, { detail: { runId, elapsedMs: performance.timeOrigin + performance.now() - emittedAt } });
          });
          return;
        }
      }
      if (performance.now() < deadline) frame = requestAnimationFrame(check);
    }
    return () => cancelAnimationFrame(frame);
  }, [firstBatchSentAt, runId, resultIndex]);

  const clamp = (point: GridPoint) => ({ row: Math.min(Math.max(0, point.row), Math.max(0, rowIds.length - 1)),
    column: Math.min(Math.max(0, point.column), Math.max(0, visibleColumns.length - 1)) });
  const active = clamp(selection.active);
  const selected = bounds({ anchor: clamp(selection.anchor), active });
  const recordPosition = recordRow === undefined ? -1 : rowIds.indexOf(recordRow);
  const rowId = record ? (recordPosition >= 0 ? recordRow! : undefined) : rowIds[active.row];
  const columnId = visibleColumns[active.column];
  const activeReference = rowId !== undefined && table?.referenceAt(rowId, columnId);
  const cellId = (row: number, column: number) => `cell-${table?.id ?? runId ?? 'preview'}-${row}-${column}`;
  const visibleActive = rowItems.some(item => item.index === active.row) && columnItems.some(item => item.index === active.column);
  const binaryCells = useMemo(() => new Set(binary?.map(([row, column]) => row + ':' + column)), [binary]);
  const slice = useMemo<VisibleSlice>(() => ({
    rowIds, columnIds: visibleColumns,
    columns: columns.map((label, id) => ({ id, label, typeHint: table?.columnTypes?.[id] })),
    cell: (row, column) => maskedCells.has(`${row}:${column}`) ? { kind: 'masked', display: rows[row]?.[column] ?? '••••' }
      : binaryCells.has(row + ':' + column) ? { kind: 'binary' } : rows[row]?.[column] ?? null,
    scope: table ? 'page' : 'loaded', truncated,
  }), [rowIds, visibleColumns, columns, table?.columnTypes, !!table, binaryCells, maskedCells, rows, truncated]);
  const rangeKey = [selected.top, selected.bottom, selected.left, selected.right].join(':');
  const [statsResult, setStats] = useState<{ slice: VisibleSlice; range: string; values: ReturnType<typeof summarize> }>();
  const stats = statsResult?.slice === slice && statsResult.range === rangeKey ? statsResult.values : undefined;
  useEffect(() => {
    if (!slice.rowIds.length || record) return;
    const frame = requestAnimationFrame(() => {
      function* values() {
        for (const row of slice.rowIds.slice(selected.top, selected.bottom + 1)) {
          for (const column of slice.columnIds.slice(selected.left, selected.right + 1)) yield slice.cell(row, column);
        }
      }
      setStats({ slice, range: rangeKey, values: summarize(values()) });
    });
    return () => cancelAnimationFrame(frame);
  }, [slice, record, rangeKey, selected.top, selected.bottom, selected.left, selected.right]);
  const pinLeft = (start: number, index: number) => start + (index < pinned.length ? horizontal.scrollOffset ?? 0 : 0);
  const inspectionColumn = record && recordColumn !== undefined ? recordColumn : columnId;
  const inspectionValue = rowId === undefined ? null : rows[rowId]?.[inspectionColumn] ?? null;

  function togglePin(column: string) {
    const names = table?.pinnedColumns ?? [];
    table?.onPinColumns?.(names.includes(column) ? names.filter(name => name !== column) : [...names, column].slice(0, 3));
    setSelection(home);
    horizontal.scrollToOffset(0);
  }

  function choose(point: GridPoint, extend: boolean, reveal: boolean) {
    const next = clamp(point);
    setSelection({ anchor: extend ? clamp(selection.anchor) : next, active: next });
    if (reveal) { vertical.scrollToIndex(next.row); if (next.column >= pinned.length) horizontal.scrollToIndex(next.column); }
  }

  function copyText(text: string) {
    void navigator.clipboard.writeText(text).then(() => { setError(''); setNotice(t('Copied to clipboard')); }).catch(problem => setError(errorMessage(problem)));
  }

  function selectedIds(): GridSelectionIds {
    if (record && rowId !== undefined) return { rowIds: [rowId], columnIds: visibleColumns };
    return { rowIds: rowIds.slice(selected.top, selected.bottom + 1), columnIds: visibleColumns.slice(selected.left, selected.right + 1) };
  }

  function copy(withHeaders = false) {
    if (!rowIds.length) return;
    const ids = selectedIds();
    copyText(toTsv(rows, columns, ids.rowIds, ids.columnIds, withHeaders));
  }

  function keyDown(event: KeyboardEvent<HTMLDivElement>) {
    if (rowId === undefined || !visibleColumns.length) return;
    if (activeReference && event.key === 'F4' && !event.altKey && !event.metaKey && !event.ctrlKey && !event.shiftKey && !event.nativeEvent.isComposing) {
      event.preventDefault();
      if (!event.repeat) activeReference.open();
      return;
    }
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'c' && !window.getSelection()?.toString()) {
      event.preventDefault(); copy(event.shiftKey); return;
    }
    if (event.nativeEvent.isComposing) return;
    if ((event.ctrlKey || event.metaKey) && !event.altKey) {
      const key = event.key.toLowerCase();
      if (key === 'd' && table?.onPaste) { event.preventDefault(); fillSelection('down'); return; }
      if (key === 'r' && table?.onPaste) { event.preventDefault(); fillSelection('right'); return; }
      if (key === 'z' && table?.onUndo) { event.preventDefault(); table.onUndo(); return; }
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

  function fillSelection(direction: 'down' | 'right', source = selected, destination = selected, repeat = false) {
    if (!table?.onPaste) return;
    const rowsToFill = rowIds.slice(destination.top, destination.bottom + 1);
    const columnsToFill = visibleColumns.slice(destination.left, destination.right + 1);
    if (rowsToFill.length * columnsToFill.length > 10_000) {
      setError(t('The range exceeds 200 rows, 10,000 cells, or 2 MiB.'));
      return;
    }
    let matrix: (string | null)[][];
    try {
      matrix = rowsToFill.map((id, y) => columnsToFill.map((column, x) => {
        const row = direction === 'down' ? rowIds[source.top + (repeat ? y % (source.bottom - source.top + 1) : 0)] : id;
        const sourceColumn = direction === 'right' ? visibleColumns[source.left + (repeat ? x % (source.right - source.left + 1) : 0)] : column;
        const value = slice.cell(row, sourceColumn);
        if (value !== null && typeof value !== 'string') throw new TypeError(t('Binary values cannot be edited in the grid.'));
        return value;
      }));
    } catch {
      setError(t('Binary values cannot be edited in the grid.'));
      return;
    }
    setError('');
    table.onPaste(matrix, rowsToFill, columnsToFill, 'update');
  }

  function finishFill() {
    const drag = fillStart.current;
    fillStart.current = undefined;
    if (!drag) return;
    const source = drag.bounds;
    if (drag.end.row > source.bottom) {
      fillSelection('down', source, { ...source, bottom: drag.end.row }, true);
    } else if (drag.end.column > source.right) {
      fillSelection('right', source, { ...source, right: drag.end.column }, true);
    }
  }

  function formatSelection(format: TextResultFormat, ids: GridSelectionIds, target?: InsertTarget) {
    const headers = ids.columnIds.map(column => columns[column]);
    const cells = ids.rowIds.map(row => ids.columnIds.map(column => rows[row]?.[column] ?? null));
    const marked = new Set(format === 'insert' ? binary?.map(([row, column]) => `${row}:${column}`) : undefined);
    return formatCells(format, headers, cells, target, (row, column) => marked.has(`${ids.rowIds[row]}:${ids.columnIds[column]}`),
      (row, column) => maskedCells.has(`${ids.rowIds[row]}:${ids.columnIds[column]}`));
  }

  function openTransfer(action: TransferDraft['action'], format: TransferDraft['format'], ids: GridSelectionIds) {
    setError('');
    setTransfer({
      ...ids, action, format, neutralizeFormulas: true, utf8Bom: false, nullMarker: 'NULL',
      target: { engine: insertDefaults?.engine ?? 'postgres', schema: insertDefaults?.schema ?? '', table: insertDefaults?.table ?? '' },
    });
  }

  function copyAs(format: TextResultFormat) {
    const ids = selectedIds();
    if (format === 'insert') openTransfer('copy', format, ids);
    else copyText(formatSelection(format, ids));
  }

  async function completeTransfer() {
    if (!transfer || transferring) return;
    setTransferring(true);
    setError('');
    try {
      const { format, action, target, rowIds, columnIds, neutralizeFormulas, utf8Bom, nullMarker } = transfer;
      if (format === 'csv') {
        if (!runId || !await ipc.exportResult({ runId, resultIndex, rowIds, columnIds, neutralizeFormulas, utf8Bom, nullMarker })) return;
      } else {
        const text = formatSelection(format, transfer, target);
        if (action === 'copy') await navigator.clipboard.writeText(text);
        else if (!await ipc.exportResultText(format, text, runId)) return;
      }
      const count = rowIds.length.toLocaleString();
      setNotice(action === 'copy' ? t('Copied to clipboard') :
        t(rowIds.length === 1 ? '{count} row exported' : '{count} rows exported').replace('{count}', count));
      setTransfer(undefined);
    } catch (problem) { setError(errorMessage(problem)); }
    finally { setTransferring(false); }
  }

  return <div className="result-grid">
    <div className="grid-tools">
      {!table && <label className="grid-filter"><Search size={14} /><input aria-label={t('Filter loaded rows')} placeholder={t('Filter loaded rows')} value={filter} onChange={event => { setFilter(event.target.value); setSelection(home); }} /></label>}
      <select aria-label={t('Row density')} value={density} onChange={event => onDensity(event.target.value as Density)}><option value="compact">{t('Compact')}</option><option value="normal">{t('Normal')}</option><option value="comfortable">{t('Comfortable')}</option></select>
      <div className="grid-column-tools"><button className="icon-button" aria-label={t('Visible columns')} aria-expanded={columnsOpen} onClick={() => setColumnsOpen(value => !value)}><Columns3 size={16} /></button>
        {columnsOpen && <div className="grid-columns" role="group" aria-label={t('Visible columns')} onKeyDown={event => { if (event.key === 'Escape') setColumnsOpen(false); }}>
          {columns.map((name, index) => <div className="column-option" key={index}><label><input type="checkbox" aria-label={`${name || t('Column')} ${index + 1}`} checked={!hidden.includes(index)} disabled={visibleColumns.length === 1 && !hidden.includes(index)} onChange={() => { setSelection(home); setHidden(current => current.includes(index) ? current.filter(item => item !== index) : [...current, index]); if (sort?.column === index) setSort(undefined); }} />{name || `${t('Column')} ${index + 1}`}</label>
            {table?.onPinColumns && <button type="button" className="quiet-button" aria-label={t('Pin column {name}').replace('{name}', name)} aria-pressed={table.pinnedColumns?.includes(name) ?? false} disabled={!table.pinnedColumns?.includes(name) && (table.pinnedColumns?.length ?? 0) >= 3} onClick={() => togglePin(name)}>{t(table.pinnedColumns?.includes(name) ? 'Unpin' : 'Pin')}</button>}</div>)}
        </div>}
      </div>
      <div className="grid-actions">
        <button type="button" className="quiet-button" aria-pressed={record} disabled={!record && !rowIds.length} onClick={() => {
          if (!record) setRecordRow(rowId);
          else if (recordPosition >= 0) choose({ ...active, row: recordPosition }, false, false);
          setRecord(!record); setInspect(false); setRecordColumn(undefined);
        }}>{t(record ? 'Grid' : 'Record')}</button>
        {table?.onGenerate && <button type="button" className="quiet-button" disabled={running} onClick={() => table.onGenerate?.(rowId ?? -1)}>{t('Generate SQL')}</button>}
        {!record && table?.onPaste && <Menu label={<ChevronDown size={13} />} title={t('Edit range')}>
          <button type="button" disabled={!rowIds.length} onClick={() => fillSelection('down')}>{t('Fill down')}</button>
          <button type="button" disabled={!rowIds.length} onClick={() => fillSelection('right')}>{t('Fill right')}</button>
          <button type="button" disabled={rowId === undefined} onClick={() => { if (rowId !== undefined) table.onPaste?.([[null]], [rowId], [columnId], 'update'); }}>{t('Stage NULL')}</button>
          <button type="button" disabled={!table.canInsert} onClick={() => setInsertText('')}>{t('Paste new rows')}</button>
          <button type="button" disabled={!table.onUndo} onClick={table.onUndo}>{t('Undo range edit')}</button>
        </Menu>}
        <button className="icon-button" aria-label={t('Copy selection')} title={`${t('Copy selection')} (${shortcutLabel(primaryShortcut('C'))})`} disabled={!rowIds.length} onClick={() => copy()}><Copy size={15} /></button>
        {!!rowIds.length && <Menu label={<ChevronDown size={13} />} title={t('Copy as')}>
          {(['json', 'markdown', 'insert'] as const).map(format => <button type="button" key={format} onClick={() => copyAs(format)}>{resultFormatLabels[format]}</button>)}
        </Menu>}
        <button className="icon-button" aria-label={t('Inspect cell')} title={`${t('Inspect cell')} (Enter)`} aria-pressed={inspect} disabled={!rowIds.length} onClick={() => setInspect(value => !value)}><PanelRight size={16} /></button>
        <button className="quiet-button" disabled={running || !ipc.desktopAvailable || (!runId && !table)}
          onClick={() => openTransfer('save', runId ? 'csv' : 'json', { rowIds, columnIds: visibleColumns })}>
          <Download size={14} /> {t('Export results')}
        </button>
      </div>
    </div>
    <div className="grid-body">
      <div className="grid-viewport" hidden={record} ref={scroll} role="grid" aria-label={t(table ? 'Table data grid' : 'Query result grid')} aria-rowcount={rowIds.length + 1} aria-colcount={visibleColumns.length + 1} aria-activedescendant={visibleActive ? cellId(active.row, active.column) : undefined} tabIndex={0} onKeyDown={keyDown}
        onPointerUp={finishFill} onPointerCancel={() => { fillStart.current = undefined; }} onPointerLeave={() => { fillStart.current = undefined; }}
        onPaste={event => { if (table?.onPaste && event.clipboardData.types.includes('text/plain')) {
          event.preventDefault(); table.onPaste(event.clipboardData.getData('text/plain'), rowIds.slice(active.row), visibleColumns.slice(active.column), 'update');
        } }}>
        <div className="grid-canvas" style={{ width: Math.max(columnSize, horizontal.getTotalSize()), height: Math.max(headerHeight, vertical.getTotalSize()) }}>
          <div className="grid-header" role="row" aria-rowindex={1}>
            <div className="grid-number" role="columnheader" style={{ width: rowNumberWidth }}>#</div>
            {columnItems.map(item => { const id = visibleColumns[item.index]; return <button type="button" className="grid-column" role="columnheader" key={id} aria-colindex={item.index + 2} aria-sort={displaySort?.column === id ? (displaySort.ascending ? 'ascending' : 'descending') : 'none'}
              data-frozen={item.index < pinned.length || undefined} style={{ left: pinLeft(item.start, item.index), width: item.size }} disabled={maskedColumnIds.has(id)} title={maskedColumnIds.has(id) ? t('Masked value') : `${columns[id]} · ${t(table ? 'sort on server' : 'sort loaded rows')}`} onClick={() => {
                const next = { column: id, ascending: displaySort?.column !== id || !displaySort.ascending };
                if (table) table.onSort(next); else setSort(next);
                setSelection(home); vertical.scrollToOffset(0);
              }}>
              <span>{columns[id] || t('(unnamed)')}</span>{displaySort?.column === id && (displaySort.ascending ? <ArrowUp size={12} /> : <ArrowDown size={12} />)}
            </button>; })}
          </div>
          {rowItems.map(item => <div className="grid-row" role="row" key={rowIds[item.index]} aria-rowindex={item.index + 2} data-source-row={rowIds[item.index]} style={{ transform: `translateY(${item.start}px)`, height: item.size }}>
            <div className="grid-number" role="rowheader" style={{ width: rowNumberWidth }}>{item.index + 1}{table?.marks.get(rowIds[item.index]) && table.marks.get(rowIds[item.index])?.kind !== 'saved' && <span className="table-mark" title={table.marks.get(rowIds[item.index])!.kind}>●</span>}</div>
            {columnItems.map(column => {
              const value = rows[rowIds[item.index]]?.[visibleColumns[column.index]] ?? null;
              const isMasked = maskedCells.has(`${rowIds[item.index]}:${visibleColumns[column.index]}`);
              const chosen = item.index >= selected.top && item.index <= selected.bottom && column.index >= selected.left && column.index <= selected.right;
              const mark = table?.marks.get(rowIds[item.index]);
              const reference = table?.referenceAt(rowIds[item.index], visibleColumns[column.index]);
              const pending = mark && (!['update', 'saved'].includes(mark.kind) || mark.columns.includes(columns[visibleColumns[column.index]])) ? mark.kind : undefined;
              return <div className={`grid-cell${chosen ? ' grid-selected' : ''}${item.index === active.row && column.index === active.column ? ' grid-active' : ''}${value == null || value === '' ? ' null-cell' : numberText.test(value) ? ' numeric-cell' : ''}`} key={column.key} role="gridcell" aria-label={isMasked ? `${t('Masked value')} ${value ?? '••••'}` : undefined} aria-readonly={isMasked || undefined} data-edit={pending} data-frozen={column.index < pinned.length || undefined} id={cellId(item.index, column.index)} aria-colindex={column.index + 2} aria-selected={chosen} style={{ left: pinLeft(column.start, column.index), width: column.size }} onClick={event => { scroll.current?.focus({ preventScroll: true }); choose({ row: item.index, column: column.index }, event.shiftKey, false); }} onDoubleClick={() => table && !isMasked ? table.onEdit(rowIds[item.index], visibleColumns[column.index]) : setInspect(true)}
                onPointerEnter={event => { if (fillStart.current && event.buttons === 1) fillStart.current.end = { row: item.index, column: column.index }; }}>
                {displayCell(value)}
                {reference && <button type="button" className="grid-reference" tabIndex={-1} aria-label={reference.label} aria-keyshortcuts="F4"
                  title={`${reference.label} (F4)`} onDoubleClick={event => event.stopPropagation()}
                  onClick={event => { event.stopPropagation(); reference.open(); }}><ArrowUpRight size={15} /></button>}
                {pending === 'saved' && mark?.savedAt !== undefined && <SavedTick key={mark.savedAt} savedAt={mark.savedAt} />}
                {table?.onPaste && item.index === selected.bottom && column.index === selected.right && <span className="grid-fill-handle" aria-hidden="true" title={t('Drag to fill')} onPointerDown={event => {
                  if (event.button !== 0) return;
                  event.preventDefault();
                  fillStart.current = { bounds: selected, end: { row: item.index, column: column.index } };
                }} />}
              </div>;
            })}
            {entrances && rowIds[item.index] < 12 && <span className="row-ink" aria-hidden="true" />}
          </div>)}
        </div>
        {!rowIds.length && <p className="table-no-rows">{t(running ? 'Waiting for rows…' : table?.reference ? 'No matching row is visible for this foreign key.' : filter ? 'No loaded rows match this filter.' : 'No rows returned.')}</p>}
      </div>
      {record && rowId === undefined && <p className="table-no-rows">{t('The selected record is outside the current filter.')}</p>}
      {record && rowId !== undefined && <RecordView slice={slice} row={rowId} move={offset => setRecordRow(rowIds[recordPosition + offset])} original={table?.original} canEdit={table?.canEdit} edit={table?.onEdit}
        inspect={id => { setRecordColumn(id); setInspect(true); }} referenceAt={table?.referenceAt} />}
      {inspect && rowId !== undefined && <CellInspector key={cellId(rowId, inspectionColumn)} value={inspectionValue} masked={maskedCells.has(`${rowId}:${inspectionColumn}`)} title={columns[inspectionColumn]} row={(record ? recordPosition : active.row) + 1} close={() => {
        setInspect(false);
        if (record) scroll.current?.parentElement?.querySelector<HTMLElement>('.record-view button:not([disabled])')?.focus();
        else scroll.current?.focus();
      }} copy={() => copyText(inspectionValue ?? 'NULL')} copyText={copyText}
        edit={table?.onEditJson && table.canEdit?.(rowId, inspectionColumn) ? () => table.onEditJson?.(rowId, inspectionColumn) : undefined} />}
    </div>
    {!record && !!rowIds.length && <div className="selection-stats" aria-label={t('Selection statistics')}>
      <span>{t('Cells')} {stats?.cells ?? '—'} · COUNT {stats?.count ?? '—'} · NULL {stats?.nulls ?? '—'} · {t('Numeric')} {stats?.numbers ?? '—'}</span>
      <span>SUM {stats?.sum ?? '—'} · AVG {stats?.avg ?? '—'} · MIN {stats?.min ?? '—'} · MAX {stats?.max ?? '—'}</span>
      {table && [...table.marks.values()].some(mark => mark.kind !== 'saved') && <span>{t('Includes pending edits')}</span>}
      <button type="button" className="quiet-button" disabled={!stats} onClick={() => {
        if (stats) copyText(`${t('Cells')} ${stats.cells}\tCOUNT ${stats.count}\tNULL ${stats.nulls}\t${t('Numeric')} ${stats.numbers}\tSUM ${stats.sum ?? '—'}\tAVG ${stats.avg ?? '—'}\tMIN ${stats.min ?? '—'}\tMAX ${stats.max ?? '—'}`);
      }}>{t('Copy statistics')}</button>
    </div>}
    <div className="grid-footer"><span>{rowIds.length.toLocaleString()} {t('shown')} · {rows.length.toLocaleString()} {t('loaded')} {truncated && `· ${t('Truncated')}`}</span><span aria-live="polite">{notice || (activeReference ? `F4 · ${activeReference.label}` : t(table ? 'Arrows to move · F2 to edit · Delete to stage removal' : 'Arrows to move · Shift to extend · Enter to inspect'))}</span></div>
    {error && !transfer && <p className="grid-error notice-error" role="alert">{error}</p>}
    {insertText !== undefined && <TableDialog title="Paste new rows" onClose={() => setInsertText(undefined)}>
      <div className="table-dialog-content input-stack">
        <p>{t('Clipboard columns are mapped from the first visible column.')}</p>
        <textarea value={insertText} onChange={event => setInsertText(event.target.value)} aria-label={t('Clipboard data')} rows={7} data-autofocus
          onPaste={event => {
            event.preventDefault();
            const { selectionStart, selectionEnd } = event.currentTarget;
            if (selectionStart === 0 && selectionEnd === event.currentTarget.value.length) setInsertText(event.clipboardData.getData('text/plain'));
            else setInsertText(event.currentTarget.value.slice(0, selectionStart) + event.clipboardData.getData('text/plain') + event.currentTarget.value.slice(selectionEnd));
          }} />
      </div>
      <footer className="dialog-footer"><button type="button" className="quiet-button" onClick={() => setInsertText(undefined)}>{t('Cancel')}</button>
        <button type="button" className="primary-button" onClick={() => { table?.onPaste?.(insertText, [], visibleColumns, 'insert'); setInsertText(undefined); }}>{t('Preview')}</button></footer>
    </TableDialog>}
    {transfer && <TableDialog title={transfer.action === 'copy' ? 'Copy as SQL INSERT' : 'Export results'} className="export-dialog"
      icon={transfer.action === 'copy' ? <Copy size={19} /> : <Download size={19} />}
      description={t(transfer.rowIds.length === 1 ? '{count} row shown · {columns} columns' : '{count} rows shown · {columns} columns')
        .replace('{count}', transfer.rowIds.length.toLocaleString()).replace('{columns}', String(transfer.columnIds.length))}
      busy={transferring} onClose={() => { setTransfer(undefined); setError(''); }}>
      <form onSubmit={event => { event.preventDefault(); void completeTransfer(); }}>
        <div className="export-fields">
          {truncated && <p className="notice-warning">{t('Only loaded preview rows are included.')}</p>}
          <fieldset disabled={transferring}>
            {transfer.action === 'save' && <label>{t('Format')} <select data-autofocus value={transfer.format} onChange={event => {
              setError(''); setTransfer({ ...transfer, format: event.target.value as TransferDraft['format'] });
            }}>
              {runId && <option value="csv">CSV</option>}
              <option value="json">JSON</option>
              <option value="markdown">Markdown</option>
              <option value="insert" disabled={!transfer.rowIds.length}>SQL INSERT</option>
            </select></label>}
            {transfer.format === 'csv' && <>
              <label><input type="checkbox" checked={transfer.neutralizeFormulas} onChange={event => setTransfer({ ...transfer, neutralizeFormulas: event.target.checked })} /> {t('Neutralize spreadsheet formulas')}</label>
              <small>{t('Turn off formula neutralizing if you will import this file again.')}</small>
              <label><input type="checkbox" checked={transfer.utf8Bom} onChange={event => setTransfer({ ...transfer, utf8Bom: event.target.checked })} /> {t('Add a UTF-8 byte order mark for Excel')}</label>
              <label>{t('NULL marker')} <input maxLength={64} value={transfer.nullMarker} onChange={event => setTransfer({ ...transfer, nullMarker: event.target.value })} /></label>
              <small>{t('Empty strings remain empty.')}</small>
            </>}
            {transfer.format === 'insert' && <>
              <label>{t('SQL dialect')} <select value={transfer.target.engine} onChange={event => {
                setTransfer({ ...transfer, target: { ...transfer.target, engine: event.target.value as Engine } });
              }}><option value="postgres">PostgreSQL</option><option value="mysql">MySQL</option><option value="sqlite">SQLite</option></select></label>
              <label>{t('Destination schema')} <input value={transfer.target.schema} onChange={event => setTransfer({ ...transfer, target: { ...transfer.target, schema: event.target.value } })} /></label>
              <label>{t('Destination table')} <input required data-autofocus={transfer.action === 'copy' || undefined} value={transfer.target.table} onChange={event => setTransfer({ ...transfer, target: { ...transfer.target, table: event.target.value } })} /></label>
            </>}
          </fieldset>
          {error && <p role="alert" className="notice-error">{error}</p>}
        </div>
        <footer className="dialog-footer"><button type="button" className="quiet-button" disabled={transferring} onClick={() => { setTransfer(undefined); setError(''); }}>{t('Cancel')}</button>
          <button className="primary-button" disabled={transferring}>{t(transfer.action === 'copy' ? 'Copy SQL' : transferring ? 'Saving…' : 'Choose file…')}</button></footer>
      </form>
    </TableDialog>}
  </div>;
}
function SavedTick({ savedAt }: { savedAt: number }) {
  const [elapsed] = useState(() => Math.max(0, Date.now() - savedAt));
  return <span className="saved-tick" style={{ animationDelay: `-${elapsed}ms` }} aria-hidden="true">✓</span>;
}
