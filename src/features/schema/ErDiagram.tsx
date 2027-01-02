import { ArrowUpRight, Grip, KeyRound, Maximize, Minus, Plus, Search, Table2 } from 'lucide-react';
import { useEffect, useMemo, useRef, useState, type KeyboardEvent, type PointerEvent } from 'react';
import { useMessage } from '../../app/strings';
import { errorMessage, type ObjectRef, type SchemaSnapshot } from '../../ipc/contracts';
import { diagramExportGraph, rasterizeDiagram } from './diagramExport';
import { CARD_WIDTH, DIAGRAM_POSITION_LIMIT, DIAGRAM_TABLE_LIMIT, diagramGraph, layoutDiagram, relationKey, shownColumns, type Position, type Positions } from './diagramLayout';
import { diagramLayout, exportDiagramImage } from './schemaDesignClient';

type Gesture = { key: string; id: number; x: number; y: number; start: Position };
const SOURCE_MIME = 'application/x-rowquill-relation';
const keysToMove = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] } as const;
const coordinate = (value: number) => Math.min(DIAGRAM_POSITION_LIMIT, Math.max(0, Math.round(value)));

export function ErDiagram({ snapshot, onOpen, onDetails, onAddSource }: { snapshot: SchemaSnapshot; onOpen: (object: ObjectRef) => void; onDetails: (object: ObjectRef) => void; onAddSource: (object: ObjectRef) => void }) {
  const t = useMessage();
  const [filter, setFilter] = useState('');
  const [focus, setFocus] = useState(() => snapshot.relations[0] ? relationKey(snapshot.relations[0].object) : '');
  const [zoom, setZoom] = useState(1);
  const [width, setWidth] = useState(675);
  const [positions, setPositions] = useState<Positions>({});
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const viewport = useRef<HTMLDivElement>(null);
  const gesture = useRef<Gesture>(null);
  const pan = useRef<Gesture>(null);
  const selected = snapshot.relations.find(relation => relationKey(relation.object) === focus);
  const visible = useMemo(() => snapshot.relations.filter(relation => relation.object.name.toLowerCase().includes(filter.trim().toLowerCase())), [snapshot, filter]);
  const tooMany = snapshot.relations.length > DIAGRAM_TABLE_LIMIT;
  const graph = useMemo(() => diagramGraph(tooMany ? [] : visible, positions), [tooMany, visible, positions]);

  useEffect(() => {
    const element = viewport.current;
    if (!element) return;
    const observer = new ResizeObserver(([entry]) => { if (entry) setWidth(entry.contentRect.width); });
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    if (tooMany) return;
    let current = true;
    setLoading(true);
    void diagramLayout(snapshot.scope).then(saved => { if (current) setPositions(layoutDiagram(snapshot, saved)); })
      .catch(issue => { if (current) { setError(errorMessage(issue)); setPositions(layoutDiagram(snapshot, {})); } })
      .finally(() => { if (current) setLoading(false); });
    return () => { current = false; };
  }, [snapshot, tooMany]);

  function jump(object: ObjectRef) {
    const key = relationKey(object);
    setFocus(key); setFilter('');
    window.requestAnimationFrame(() => {
      const node = [...(viewport.current?.querySelectorAll<HTMLButtonElement>('[data-relation]') ?? [])].find(item => item.dataset.relation === key);
      node?.focus(); node?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    });
  }

  function move(key: string, x: number, y: number) {
    setPositions(current => ({ ...current, [key]: { ...current[key], x: coordinate(x), y: coordinate(y) } }));
    setNotice('');
  }

  function nudge(event: KeyboardEvent, key: string) {
    if (!(event.key in keysToMove)) return;
    event.preventDefault();
    const [x, y] = keysToMove[event.key as keyof typeof keysToMove];
    const position = positions[key];
    const step = event.shiftKey ? 30 : 10;
    move(key, position.x + x * step, position.y + y * step);
  }

  function arrange() {
    setNotice('');
    setPositions(current => Object.fromEntries(Object.entries(layoutDiagram(snapshot, {})).map(([key, position]) => [key, { ...position, collapsed: current[key]?.collapsed }])));
  }

  function startCard(event: PointerEvent<HTMLButtonElement>, key: string) {
    if (event.button !== 0) return;
    gesture.current = { id: event.pointerId, key, x: event.clientX, y: event.clientY, start: positions[key] };
    event.currentTarget.setPointerCapture(event.pointerId);
  }

  function moveCard(event: PointerEvent<HTMLButtonElement>) {
    const drag = gesture.current;
    if (drag?.id === event.pointerId) move(drag.key, drag.start.x + (event.clientX - drag.x) / zoom, drag.start.y + (event.clientY - drag.y) / zoom);
  }

  async function save() {
    setBusy(true); setError(''); setNotice('');
    try { await diagramLayout(snapshot.scope, positions); setNotice(t('Diagram layout saved.')); }
    catch (issue) { setError(errorMessage(issue)); }
    finally { setBusy(false); }
  }

  async function exportImage(format: 'svg' | 'png') {
    setBusy(true); setError(''); setNotice('');
    try {
      const image = diagramExportGraph(graph);
      const saved = await exportDiagramImage(format === 'svg' ? { format, graph: image } : { format, bytes: await rasterizeDiagram(image) });
      if (saved) setNotice(t('Diagram image saved.'));
    } catch (issue) { setError(errorMessage(issue)); }
    finally { setBusy(false); }
  }

  const related = selected?.foreignKeys ?? [];
  const incoming = snapshot.relations.flatMap(relation => relation === selected ? [] : relation.foreignKeys
    .filter(key => relationKey(key.target) === focus).map(key => ({ relation, key })));
  return <div className="er-workspace">
    <div className="er-toolbar">
      <label className="er-search"><Search size={15} /><input aria-label={t('Filter diagram relations')} placeholder={t('Filter diagram relations')} value={filter} onChange={event => setFilter(event.target.value)} /></label>
      <span className="er-count">{visible.length} {t('relations')}</span>
      <button className="quiet-button" disabled={loading || busy || tooMany} onClick={arrange}>{t('Auto arrange')}</button>
      <button className="quiet-button" disabled={loading || busy || tooMany} onClick={() => void save()}>{t('Save layout')}</button>
      <button className="quiet-button" disabled={!graph.cards.length || busy} onClick={() => void exportImage('svg')}>{t('Export SVG')}</button>
      <button className="quiet-button" disabled={!graph.cards.length || busy} onClick={() => void exportImage('png')}>{t('Export PNG')}</button>
      <div className="er-zoom">
        <button className="icon-button" aria-label={t('Zoom out')} disabled={zoom <= 0.2} onClick={() => setZoom(value => Math.max(0.2, value - 0.15))}><Minus size={15} /></button>
        <button className="quiet-button" aria-label={t('Reset zoom')} onClick={() => setZoom(1)}>{Math.round(zoom * 100)}%</button>
        <button className="icon-button" aria-label={t('Zoom in')} disabled={zoom >= 1.6} onClick={() => setZoom(value => Math.min(1.6, value + 0.15))}><Plus size={15} /></button>
        <button className="icon-button" aria-label={t('Fit diagram width')} onClick={() => setZoom(Math.max(0.2, Math.min(1, width / graph.width)))}><Maximize size={15} /></button>
      </div>
    </div>
    {tooMany && <p className="notice-error tool-status" role="alert">{t('This diagram supports up to 200 relations.')}</p>}
    {error && <p className="notice-error tool-status" role="alert">{t(error)}</p>}
    {notice && <p className="tool-status" role="status">{notice}</p>}
    <div className="er-body">
      <div className="er-viewport" ref={viewport} tabIndex={0} aria-label={t('Entity relationship diagram')} aria-description={t('Drag the background or use arrow keys to pan.')}
        onKeyDown={event => {
          if (event.target !== event.currentTarget || !(event.key in keysToMove)) return;
          const [x, y] = keysToMove[event.key as keyof typeof keysToMove];
          event.preventDefault(); event.currentTarget.scrollBy(x * 50, y * 50);
        }}
        onPointerDown={event => {
          if (event.button !== 0 && event.button !== 1 || (event.target as Element).closest('.er-card')) return;
          const view = event.currentTarget;
          pan.current = { id: event.pointerId, key: '', x: event.clientX, y: event.clientY, start: { x: view.scrollLeft, y: view.scrollTop } };
          view.setPointerCapture(event.pointerId); event.preventDefault();
        }}
        onPointerMove={event => {
          const drag = pan.current;
          if (drag?.id === event.pointerId) event.currentTarget.scrollTo(drag.start.x - (event.clientX - drag.x), drag.start.y - (event.clientY - drag.y));
        }}
        onLostPointerCapture={event => { if (pan.current?.id === event.pointerId) pan.current = null; }}>
        {graph.cards.length ? <div className="er-surface" style={{ width: graph.width * zoom, height: graph.height * zoom }}>
          <div className="er-stage" style={{ width: graph.width, height: graph.height, transform: `scale(${zoom})` }}>
            <svg className="er-edges" aria-label={t('Foreign keys')} width={graph.width} height={graph.height}>
              {graph.edges.map(({ from, to, x1, y1, bend1, bend2, x2, y2, label }, index) => {
                const back = x2 + (bend2 >= x2 ? 7 : -7);
                return <path key={`${index}:${from}:${to}`} className={focus === from || focus === to ? 'er-edge-active' : ''} d={`M ${x1} ${y1} C ${bend1} ${y1} ${bend2} ${y2} ${x2} ${y2} M ${back} ${y2 - 4} L ${x2} ${y2} L ${back} ${y2 + 4}`}><title>{label}</title></path>;
              })}
            </svg>
            {graph.cards.map(card => {
              const { key, relation, position, height } = card;
              const columns = shownColumns(card);
              return <section key={key} className={`er-card${focus === key ? ' er-active' : ''}`} style={{ top: position.y, left: position.x, width: CARD_WIDTH, height }}>
                <div className="er-card-header">
                  <button className="er-title" type="button" data-relation={key} aria-pressed={focus === key} aria-description={t('Drag or use arrow keys to move the table.')} onFocus={() => setFocus(key)} onClick={() => setFocus(key)} title={relation.object.name}
                    onKeyDown={event => nudge(event, key)} onPointerDown={event => startCard(event, key)} onPointerMove={moveCard} onLostPointerCapture={() => { gesture.current = null; }}>
                    <Table2 size={14} /><strong>{relation.object.name}</strong><small>{relation.object.kind}</small>
                  </button>
                  <button className="icon-button er-source-grip" type="button" draggable aria-label={`${t('Add to query')}: ${relation.object.name}`} title={t('Drag to query builder or press Enter')}
                    onClick={() => onAddSource(relation.object)} onDragStart={event => { event.dataTransfer.effectAllowed = 'copy'; event.dataTransfer.setData(SOURCE_MIME, key); }}><Grip size={14} /></button>
                </div>
                {!!columns.length && <ul>{columns.map(column => <li key={column.name}>
                  {relation.primaryKey.includes(column.name) ? <KeyRound size={12} aria-label={t('Primary key')} /> : <span className="er-key-spacer" />}
                  <span title={column.name}>{column.name}</span><small title={column.dataType}>{column.dataType}</small>
                </li>)}</ul>}
                {!position.collapsed && relation.columns.length > columns.length && <span className="er-extra">+{relation.columns.length - columns.length} {t('columns')}</span>}
              </section>;
            })}
          </div>
        </div> : !tooMany && <p className="tools-empty">{t(loading ? 'Loading diagram layout…' : 'No relations match this view.')}</p>}
      </div>
      <aside className="er-inspector" aria-label={t('Diagram inspector')}>
        <div className="er-drop-zone" onDragOver={event => {
          if (event.dataTransfer.types.includes(SOURCE_MIME)) { event.preventDefault(); event.dataTransfer.dropEffect = 'copy'; }
        }} onDrop={event => {
          const relation = snapshot.relations.find(item => relationKey(item.object) === event.dataTransfer.getData(SOURCE_MIME));
          if (relation) { event.preventDefault(); onAddSource(relation.object); }
        }}>{t('Drop a table to build a query')}</div>
        {selected ? <><h3>{selected.object.name}</h3>
          <div className="er-inspector-actions">
            <button className="quiet-button" onClick={() => onOpen(selected.object)}>{t('Open table data')} <ArrowUpRight size={13} /></button>
            <button className="quiet-button" onClick={() => onDetails(selected.object)}>{t('Show object definition')}</button>
            <button className="quiet-button" disabled={!positions[focus]} onClick={() => { setNotice(''); setPositions(current => ({ ...current, [focus]: { ...current[focus], collapsed: !current[focus]?.collapsed } })); }}>{t(positions[focus]?.collapsed ? 'Expand table' : 'Collapse table')}</button>
          </div>
          <h4>{t('Foreign keys')}</h4>
          {related.length || incoming.length ? <ul className="er-links">
            {related.map(key => {
              const local = key.target.connectionId === snapshot.scope.connectionId && key.target.schema === snapshot.scope.name;
              const label = `${key.columns.join(', ')} → ${local ? '' : `${key.target.schema ?? ''}.`}${key.target.name}${key.targetColumns.length ? ` (${key.targetColumns.join(', ')})` : ''}`;
              return <li key={key.name}><strong>{key.name}</strong>{!local && snapshot.engine === 'mysql' ? <span>{label}</span>
                : <button className="quiet-button" onClick={() => local && snapshot.relations.some(item => relationKey(item.object) === relationKey(key.target)) ? jump(key.target) : onDetails(key.target)}>{label}</button>}</li>;
            })}
            {incoming.map(({ relation, key }) => <li key={`${relationKey(relation.object)}:${key.name}`}><strong>{t('Referenced by')}</strong><button className="quiet-button" onClick={() => jump(relation.object)}>{relation.object.name} · {key.name}</button></li>)}
          </ul> : <p>{t('No foreign keys in this diagram.')}</p>}
        </> : <p>{t('Select a relation to inspect it.')}</p>}
      </aside>
    </div>
  </div>;
}
