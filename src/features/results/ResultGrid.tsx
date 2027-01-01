import { useVirtualizer } from '@tanstack/react-virtual';
import { ArrowDown, ArrowUp, ArrowUpRight, ChevronDown, Columns3, Copy, Download, PanelRight, Search } from 'lucide-react';
import { useDeferredValue, useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import { useMessage } from '../../app/strings';
import { primaryShortcut, shortcutLabel } from '../../app/actions';
import * as ipc from '../../ipc/client';
import { errorMessage, type BinaryCell, type Engine, type Row } from '../../ipc/contracts';
import { Menu } from '../../app/Menu';
import { CellInspector } from './CellInspector';
import { TableDialog } from '../table/EditDiff';
import { bounds, numberText, orderedRows, rowHeights, toTsv, type Density, type GridPoint, type GridSelection, type SortOrder } from './gridModel';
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
  table?: { id: string; sort?: SortOrder; onSort: (sort: SortOrder) => void; onEdit: (row: number, column: number) => void;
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

export function ResultGrid({ rows, columns, runId, firstBatchSentAt, truncated, running, density, onDensity, resultIndex = 0, table, entrances, insertDefaults, binary }: Props) {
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
  const [selection, setSelection] = useState<GridSelection>(home);
  const [transfer, setTransfer] = useState<TransferDraft>();
  const [transferring, setTransferring] = useState(false);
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
  const rowId = rowIds[active.row];
  const columnId = visibleColumns[active.column];
  const value = rows[rowId]?.[columnId] ?? null;
  const activeReference = rowId !== undefined && table?.referenceAt(rowId, columnId);
  const cellId = (row: number, column: number) => `cell-${table?.id ?? runId ?? 'preview'}-${row}-${column}`;
  const visibleActive = rowItems.some(item => item.index === active.row) && columnItems.some(item => item.index === active.column);

  function choose(point: GridPoint, extend: boolean, reveal: boolean) {
    const next = clamp(point);
    setSelection({ anchor: extend ? clamp(selection.anchor) : next, active: next });
    if (reveal) { vertical.scrollToIndex(next.row); horizontal.scrollToIndex(next.column); }
  }

  function copyText(text: string) {
    void navigator.clipboard.writeText(text).then(() => { setError(''); setNotice(t('Copied to clipboard')); }).catch(problem => setError(errorMessage(problem)));
  }

  function selectedIds(): GridSelectionIds {
    return { rowIds: rowIds.slice(selected.top, selected.bottom + 1), columnIds: visibleColumns.slice(selected.left, selected.right + 1) };
  }

  function copy(withHeaders = false) {
    if (!rowIds.length) return;
    const ids = selectedIds();
    copyText(toTsv(rows, columns, ids.rowIds, ids.columnIds, withHeaders));
  }

  function keyDown(event: KeyboardEvent<HTMLDivElement>) {
    if (!rowIds.length || !visibleColumns.length) return;
    if (activeReference && event.key === 'F4' && !event.altKey && !event.metaKey && !event.ctrlKey && !event.shiftKey && !event.nativeEvent.isComposing) {
      event.preventDefault();
      if (!event.repeat) activeReference.open();
      return;
    }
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

  function formatSelection(format: TextResultFormat, ids: GridSelectionIds, target?: InsertTarget) {
    const headers = ids.columnIds.map(column => columns[column]);
    const cells = ids.rowIds.map(row => ids.columnIds.map(column => rows[row]?.[column] ?? null));
    const marked = new Set(format === 'insert' ? binary?.map(([row, column]) => `${row}:${column}`) : undefined);
    return formatCells(format, headers, cells, target, (row, column) => marked.has(`${ids.rowIds[row]}:${ids.columnIds[column]}`));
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
        else if (!await ipc.exportResultText(format, text)) return;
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
          {columns.map((name, index) => <label key={index}><input type="checkbox" aria-label={`${name || t('Column')} ${index + 1}`} checked={!hidden.includes(index)} disabled={visibleColumns.length === 1 && !hidden.includes(index)} onChange={() => { setSelection(home); setHidden(current => current.includes(index) ? current.filter(item => item !== index) : [...current, index]); if (sort?.column === index) setSort(undefined); }} />{name || `${t('Column')} ${index + 1}`}</label>)}
        </div>}
      </div>
      <div className="grid-actions">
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
      <div className="grid-viewport" ref={scroll} role="grid" aria-label={t(table ? 'Table data grid' : 'Query result grid')} aria-rowcount={rowIds.length + 1} aria-colcount={visibleColumns.length + 1} aria-activedescendant={visibleActive ? cellId(active.row, active.column) : undefined} tabIndex={0} onKeyDown={keyDown}>
        <div className="grid-canvas" style={{ width: Math.max(columnSize, horizontal.getTotalSize()), height: Math.max(headerHeight, vertical.getTotalSize()) }}>
          <div className="grid-header" role="row" aria-rowindex={1}>
            <div className="grid-number" role="columnheader" style={{ width: rowNumberWidth }}>#</div>
            {columnItems.map(item => { const id = visibleColumns[item.index]; return <button type="button" className="grid-column" role="columnheader" key={id} aria-colindex={item.index + 2} aria-sort={displaySort?.column === id ? (displaySort.ascending ? 'ascending' : 'descending') : 'none'}
              style={{ left: item.start, width: item.size }} title={`${columns[id]} · ${t(table ? 'sort on server' : 'sort loaded rows')}`} onClick={() => {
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
              const chosen = item.index >= selected.top && item.index <= selected.bottom && column.index >= selected.left && column.index <= selected.right;
              const mark = table?.marks.get(rowIds[item.index]);
              const reference = table?.referenceAt(rowIds[item.index], visibleColumns[column.index]);
              const pending = mark && (!['update', 'saved'].includes(mark.kind) || mark.columns.includes(columns[visibleColumns[column.index]])) ? mark.kind : undefined;
              return <div className={`grid-cell${chosen ? ' grid-selected' : ''}${item.index === active.row && column.index === active.column ? ' grid-active' : ''}${value == null || value === '' ? ' null-cell' : numberText.test(value) ? ' numeric-cell' : ''}`} key={column.key} role="gridcell" data-edit={pending} id={cellId(item.index, column.index)} aria-colindex={column.index + 2} aria-selected={chosen} style={{ left: column.start, width: column.size }} onClick={event => { scroll.current?.focus({ preventScroll: true }); choose({ row: item.index, column: column.index }, event.shiftKey, false); }} onDoubleClick={() => table ? table.onEdit(rowIds[item.index], visibleColumns[column.index]) : setInspect(true)}>
                {displayCell(value)}
                {reference && <button type="button" className="grid-reference" tabIndex={-1} aria-label={reference.label} aria-keyshortcuts="F4"
                  title={`${reference.label} (F4)`} onDoubleClick={event => event.stopPropagation()}
                  onClick={event => { event.stopPropagation(); reference.open(); }}><ArrowUpRight size={15} /></button>}
                {pending === 'saved' && mark?.savedAt !== undefined && <SavedTick key={mark.savedAt} savedAt={mark.savedAt} />}
              </div>;
            })}
            {entrances && rowIds[item.index] < 12 && <span className="row-ink" aria-hidden="true" />}
          </div>)}
        </div>
        {!rowIds.length && <p className="table-no-rows">{t(running ? 'Waiting for rows…' : table?.reference ? 'No matching row is visible for this foreign key.' : filter ? 'No loaded rows match this filter.' : 'No rows returned.')}</p>}
      </div>
      {inspect && rowId !== undefined && <CellInspector value={value} title={columns[columnId]} row={active.row + 1} close={() => { setInspect(false); scroll.current?.focus(); }} copy={() => copyText(value ?? 'NULL')} />}
    </div>
    <div className="grid-footer"><span>{rowIds.length.toLocaleString()} {t('shown')} · {rows.length.toLocaleString()} {t('loaded')} {truncated && `· ${t('Truncated')}`}</span><span aria-live="polite">{notice || (activeReference ? `F4 · ${activeReference.label}` : t(table ? 'Arrows to move · F2 to edit · Delete to stage removal' : 'Arrows to move · Shift to extend · Enter to inspect'))}</span></div>
    {error && !transfer && <p className="grid-error notice-error" role="alert">{error}</p>}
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
