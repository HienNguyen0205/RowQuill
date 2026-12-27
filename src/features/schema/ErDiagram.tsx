import { ArrowUpRight, KeyRound, Maximize, Minus, Plus, Search, Table2 } from 'lucide-react';
import { useEffect, useMemo, useRef, useState } from 'react';
import type { ObjectRef, RelationShape, SchemaSnapshot } from '../../ipc/contracts';
import { useMessage } from '../../app/strings';

const CARD = 230;
const GAP = 58;
const MARGIN = 26;

function position(relations: RelationShape[], columns: number) {
  const rowHeights: number[] = [];
  const cards = relations.map((relation, index) => {
    const row = Math.floor(index / columns);
    const height = 53 + Math.min(relation.columns.length, 7) * 23 + (relation.columns.length > 7 ? 20 : 0);
    rowHeights[row] = Math.max(height, rowHeights[row] ?? 0);
    return { relation, row, x: MARGIN + (index % columns) * (CARD + GAP), height };
  });
  const offsets: number[] = [];
  let next = MARGIN;
  for (const height of rowHeights) { offsets.push(next); next += height + GAP; }
  return { cards: cards.map(card => ({ ...card, y: offsets[card.row] })), width: MARGIN * 2 + CARD * columns + GAP * (columns - 1), height: next };
}

export function ErDiagram({ snapshot, onOpen, onDetails }: { snapshot: SchemaSnapshot; onOpen: (object: ObjectRef) => void; onDetails: (object: ObjectRef) => void }) {
  const t = useMessage();
  const [filter, setFilter] = useState('');
  const [focus, setFocus] = useState(snapshot.relations[0]?.object.name ?? '');
  const [zoom, setZoom] = useState(1);
  const [width, setWidth] = useState(675);
  const viewport = useRef<HTMLDivElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const selected = snapshot.relations.find(relation => relation.object.name === focus);
  const visible = useMemo(() => snapshot.relations.filter(relation => relation.object.name.toLowerCase().includes(filter.trim().toLowerCase())), [snapshot, filter]);
  const columns = Math.max(1, Math.min(visible.length, 4, Math.floor(((width - MARGIN * 2) / zoom + GAP) / (CARD + GAP))));
  const graph = useMemo(() => position(visible, columns), [visible, columns]);

  useEffect(() => {
    const element = viewport.current;
    if (!element) return;
    const observer = new ResizeObserver(([entry]) => { if (entry) setWidth(entry.contentRect.width); });
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    const element = canvas.current;
    if (!element) return;
    const ctx = element.getContext('2d');
    if (!ctx) return;
    const ratio = Math.min(2, window.devicePixelRatio || 1, 24_000 / graph.height, Math.sqrt(18_000_000 / (graph.width * graph.height)));
    element.width = graph.width * ratio;
    element.height = graph.height * ratio;
    ctx.scale(ratio, ratio);
    const theme = getComputedStyle(element);
    const positions = new Map(graph.cards.map(card => [card.relation.object.name, card]));
    for (const from of graph.cards) {
      for (const key of from.relation.foreignKeys) {
        if (key.target.schema !== snapshot.scope.name) continue;
        const to = positions.get(key.target.name);
        if (!to) continue;
        const active = focus === from.relation.object.name || focus === to.relation.object.name;
        ctx.strokeStyle = theme.getPropertyValue(active ? '--accent' : '--muted').trim();
        ctx.globalAlpha = active ? 0.95 : 0.35;
        ctx.lineWidth = active ? 2 : 1;
        ctx.beginPath();
        const first = from.relation.columns.findIndex(column => column.name === key.columns[0]);
        const last = to.relation.columns.findIndex(column => column.name === key.targetColumns[0]);
        const y1 = from.y + (first >= 0 && first < 7 ? 53 + first * 23 : 22);
        const y2 = to.y + (last >= 0 && last < 7 ? 53 + last * 23 : 22);
        const drawEdge = (start: number, end: number, firstBend: number, secondBend: number, endY: number) => {
          ctx.moveTo(start, y1); ctx.bezierCurveTo(firstBend, y1, secondBend, endY, end, endY);
          const back = end + Math.sign(secondBend - end) * 7;
          ctx.moveTo(back, endY - 4); ctx.lineTo(end, endY); ctx.lineTo(back, endY + 4);
        };
        if (from === to || from.x === to.x) {
          const x = from.x + CARD;
          drawEdge(x, x, x + 33, x + 33, y2 + 12);
        } else {
          const right = to.x > from.x;
          const x1 = from.x + (right ? CARD : 0);
          const x2 = to.x + (right ? 0 : CARD);
          const bend = (x1 + x2) / 2;
          drawEdge(x1, x2, bend, bend, y2);
        }
        ctx.stroke();
      }
    }
  }, [focus, graph, snapshot.scope.name]);

  function jump(name: string) {
    setFocus(name); setFilter('');
    window.requestAnimationFrame(() => {
      const node = [...(viewport.current?.querySelectorAll<HTMLButtonElement>('[data-relation]') ?? [])].find(item => item.dataset.relation === name);
      node?.focus(); node?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    });
  }

  const related = selected?.foreignKeys ?? [];
  const incoming = snapshot.relations.flatMap(relation => relation === selected ? [] : relation.foreignKeys
    .filter(key => key.target.schema === snapshot.scope.name && key.target.name === focus).map(key => ({ relation, key })));
  return <div className="er-workspace">
    <div className="er-toolbar">
      <label className="er-search"><Search size={15} /><input aria-label={t('Filter diagram relations')} placeholder={t('Filter diagram relations')} value={filter} onChange={event => setFilter(event.target.value)} /></label>
      <span className="er-count">{visible.length} {t('relations')}</span>
      <div className="er-zoom">
        <button className="icon-button" aria-label={t('Zoom out')} disabled={zoom <= 0.65} onClick={() => setZoom(value => Math.max(0.65, value - 0.15))}><Minus size={15} /></button>
        <button className="quiet-button" aria-label={t('Reset zoom')} onClick={() => setZoom(1)}>{Math.round(zoom * 100)}%</button>
        <button className="icon-button" aria-label={t('Zoom in')} disabled={zoom >= 1.6} onClick={() => setZoom(value => Math.min(1.6, value + 0.15))}><Plus size={15} /></button>
        <button className="icon-button" aria-label={t('Fit diagram width')} onClick={() => setZoom(Math.max(0.65, Math.min(1, width / graph.width)))}><Maximize size={15} /></button>
      </div>
    </div>
    <div className="er-body">
      <div className="er-viewport" ref={viewport} tabIndex={0} aria-label={t('Entity relationship diagram')}>
        {graph.cards.length ? <div className="er-surface" style={{ width: graph.width * zoom, height: graph.height * zoom }}>
          <div className="er-stage" style={{ width: graph.width, height: graph.height, transform: `scale(${zoom})` }}>
            <canvas ref={canvas} aria-hidden="true" style={{ width: graph.width, height: graph.height }} />
            {graph.cards.map(({ relation, x, y, height }) => <section key={relation.object.name} className={`er-card${focus === relation.object.name ? ' er-active' : ''}`} style={{ top: y, left: x, width: CARD, height }}>
              <button type="button" data-relation={relation.object.name} aria-pressed={focus === relation.object.name} onFocus={() => setFocus(relation.object.name)} onClick={() => setFocus(relation.object.name)} title={relation.object.name}><Table2 size={14} /><strong>{relation.object.name}</strong><small>{relation.object.kind}</small></button>
              <ul>{relation.columns.slice(0, 7).map(column => <li key={column.name}>
                {relation.primaryKey.includes(column.name) ? <KeyRound size={12} aria-label={t('Primary key')} /> : <span className="er-key-spacer" />}
                <span title={column.name}>{column.name}</span><small title={column.dataType}>{column.dataType}</small>
              </li>)}</ul>
              {relation.columns.length > 7 && <span className="er-extra">+{relation.columns.length - 7} {t('columns')}</span>}
            </section>)}
          </div>
        </div> : <p className="tools-empty">{t('No relations match this view.')}</p>}
      </div>
      <aside className="er-inspector" aria-label={t('Diagram inspector')}>
        {selected ? <><h3>{selected.object.name}</h3>
          <div className="er-inspector-actions"><button className="quiet-button" onClick={() => onOpen(selected.object)}>{t('Open table data')} <ArrowUpRight size={13} /></button><button className="quiet-button" onClick={() => onDetails(selected.object)}>{t('Show object definition')}</button></div>
          <h4>{t('Foreign keys')}</h4>
          {related.length || incoming.length ? <ul className="er-links">
            {related.map(key => {
              const local = key.target.schema === snapshot.scope.name;
              const label = `${key.columns.join(', ')} → ${local ? '' : `${key.target.schema ?? ''}.`}${key.target.name}${key.targetColumns.length ? ` (${key.targetColumns.join(', ')})` : ''}`;
              return <li key={key.name}><strong>{key.name}</strong>{!local && snapshot.engine === 'mysql'
                ? <span>{label}</span>
                : <button className="quiet-button" onClick={() => local && snapshot.relations.some(item => item.object.name === key.target.name) ? jump(key.target.name) : onDetails(key.target)}>{label}</button>}</li>;
            })}
            {incoming.map(({ relation, key }) => <li key={`${relation.object.name}:${key.name}`}><strong>{t('Referenced by')}</strong><button className="quiet-button" onClick={() => jump(relation.object.name)}>{relation.object.name} · {key.name}</button></li>)}
          </ul> : <p>{t('No foreign keys in this diagram.')}</p>}
        </> : <p>{t('Select a relation to inspect it.')}</p>}
      </aside>
    </div>
  </div>;
}
