import { useVirtualizer } from '@tanstack/react-virtual';
import { useEffect, useId, useMemo, useRef, useState } from 'react';
import { searchKey, useMessage } from '../../app/strings';
import type { SqlOutlineEntry } from '../../ipc/contracts';

export function SqlOutline({ entries, cursor, onJump, error }: {
  entries?: SqlOutlineEntry[]; cursor: number; onJump: (offset: number) => void; error: string;
}) {
  const t = useMessage();
  const id = useId();
  const scroller = useRef<HTMLDivElement>(null);
  const [filter, setFilter] = useState('');
  const [chosen, setChosen] = useState<number>();
  const rows = useMemo(() => {
    const depths: number[] = [];
    return (entries ?? []).map((entry, index) => {
      const depth = entry.parent == null ? 0 : (depths[entry.parent] ?? 0) + 1;
      depths.push(depth);
      return { entry, index, depth };
    }).filter(({ entry }) => searchKey(entry.label).includes(searchKey(filter)));
  }, [entries, filter]);
  const current = rows.reduce((active, { entry }, index) => entry.startUtf16 <= cursor && cursor < entry.endUtf16 ? index : active, -1);
  const selected = chosen === undefined ? Math.max(current, 0) : Math.min(chosen, Math.max(rows.length - 1, 0));
  const virtual = useVirtualizer({ count: rows.length, getScrollElement: () => scroller.current, estimateSize: () => 28, overscan: 5 });
  const visible = virtual.getVirtualItems();
  useEffect(() => { if (rows.length) virtual.scrollToIndex(selected, { align: 'auto' }); }, [selected, rows, virtual]);
  function select(index: number) {
    setChosen(undefined);
    if (rows[index]) onJump(rows[index].entry.startUtf16);
  }
  const kinds = { cte: 'CTE', statement: t('Statement'), routine: t('Routine') };
  return <section className="sql-analysis-panel" aria-label={t('Outline')}>
    <div className="sql-analysis-controls"><input type="search" aria-label={t('Filter outline')} placeholder={t('Filter outline')} value={filter}
      onChange={event => { setFilter(event.target.value); setChosen(undefined); }} /><span>{rows.length} {t('outline entries')}</span></div>
    {error && <p role="alert">{error}</p>}
    {!entries && !error && <p role="status">{t('Analyzing SQL…')}</p>}
    {!!entries && !rows.length && <p role="status">{t('No matching outline entries.')}</p>}
    <div className="sql-outline-list" ref={scroller} role="listbox" tabIndex={0} aria-label={t('Outline entries')}
      aria-activedescendant={visible.some(item => item.index === selected) ? `${id}-${selected}` : undefined}
      onBlur={() => setChosen(undefined)} onKeyDown={event => {
        if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); select(selected); }
        const position = { ArrowUp: selected - 1, ArrowDown: selected + 1, Home: 0, End: rows.length - 1 }[event.key];
        if (position !== undefined) { event.preventDefault(); setChosen(Math.max(0, Math.min(position, rows.length - 1))); }
      }}>
      <div style={{ height: virtual.getTotalSize(), position: 'relative' }}>{visible.map(item => {
        const { entry, depth, index } = rows[item.index];
        return <div key={index} id={`${id}-${item.index}`} role="option" aria-posinset={item.index + 1} aria-setsize={rows.length} aria-selected={selected === item.index}
          style={{ top: item.start, height: item.size, paddingInlineStart: 8 + 14 * depth }} onClick={() => select(item.index)}>
          <small>{kinds[entry.kind]}</small><span>{entry.label}</span><small>{t('Line')} {entry.line}</small>
        </div>;
      })}</div>
    </div>
  </section>;
}
