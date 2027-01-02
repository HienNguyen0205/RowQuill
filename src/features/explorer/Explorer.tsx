import { defaultRangeExtractor, useVirtualizer } from '@tanstack/react-virtual';
import { Braces, ChevronRight, Columns3, Copy, Database, Eye, Folder, ListOrdered, LoaderCircle, MoreHorizontal, Plus, RefreshCw, Search, Table2 } from 'lucide-react';
import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import { useMessage } from '../../app/strings';
import { debuggerShortcut, ignoreShortcut, keyboardShortcut, shortcutLabel } from '../../app/actions';
import * as ipc from '../../ipc/client';
import { errorMessage, type CatalogPage, type ConnectionProfile, type FavoriteAction, type ObjectRef } from '../../ipc/contracts';
import { databaseRef, isInScope, objectKey, qualifiedName, withCatalogPage } from './objectSearch';
import { engineNames, engineOf } from '../connections/connections';
import type { SchemaMode } from '../schema/SchemaTools';
import type { DataMode } from '../schema/DataTools';

interface NodeState { object: ObjectRef; page?: CatalogPage; expanded: boolean; error?: string; request?: number }
interface VisibleNode { object: ObjectRef; key: string; level: number; parent?: string; title: string; profile: ConnectionProfile; position: number; siblings: number; favorite?: boolean; favoriteGroup?: boolean }
interface Props {
  profiles: ConnectionProfile[]; activeId?: string; searchOpen: boolean;
  initialSearch?: string; searchShortcut?: string;
  onCloseSearch: () => void; onOpenSearch: () => void;
  onAdd: () => void; onEdit: (profile: ConnectionProfile) => void;
  onRemove: (profile: ConnectionProfile) => void;
  onActivate: (connectionId: string) => void; onPreview: (object: ObjectRef) => void;
  onBrowse?: (object: ObjectRef) => void;
  onDetails?: (object: ObjectRef) => void;
  onDebug?: (object: ObjectRef) => void;
  onDraft?: (object: ObjectRef, count: boolean) => void;
  onGenerate?: (object: ObjectRef) => void;
  favorites?: readonly ObjectRef[];
  missingFavorites?: ReadonlySet<string>;
  onFavorite?: (object: ObjectRef, action: FavoriteAction) => void;
  onOpenFavorite?: (object: ObjectRef) => void;
  onSchemaTools?: (mode: SchemaMode, scope: ObjectRef) => void;
  onDataTools?: (mode: DataMode, object: ObjectRef) => void;
}

const icons = { database: Database, schema: Folder, table: Table2, view: Eye, column: Columns3, sequence: ListOrdered, function: Braces };
const canPreview = (object: ObjectRef) => object.kind === 'table' || object.kind === 'view';
const hasDefinition = (object: ObjectRef) => canPreview(object) || object.kind === 'sequence' || object.kind === 'function';
const expands = (object: ObjectRef) => object.kind === 'database' || object.kind === 'schema' || canPreview(object);
const ungrouped = 'Saved connections';
const groupName = (profile: ConnectionProfile) => profile.group || ungrouped;
const rowHeight = 29;
// Keeps a revealed row clear of the sticky heading.
const headingSpace = 50;
const canDebug = (row: VisibleNode) => row.object.kind === 'function' && engineOf(row.profile) === 'postgres';

export const Explorer = memo(function Explorer(props: Props) {
  const t = useMessage();
  const favoritesLabel = t('Favorites');
  const missingLabel = t('Object not found');
  const [nodes, setNodes] = useState<Record<string, NodeState>>({});
  const [current, setCurrent] = useState('');
  const [menu, setMenu] = useState('');
  const [notice, setNotice] = useState('');
  const [filter, setFilter] = useState('');
  const [closedFavorites, setClosedFavorites] = useState<string[]>([]);
  const sequence = useRef(0);
  const tree = useRef<HTMLDivElement>(null);
  const wantedFocus = useRef('');
  const [treeTop, setTreeTop] = useState(0);
  const rows = useMemo(() => {
    const number = (list: Omit<VisibleNode, 'position' | 'siblings'>[]) => {
      const counts = new Map<string | undefined, number>();
      const placed = list.map(row => {
        const position = (counts.get(row.parent) ?? 0) + 1;
        counts.set(row.parent, position);
        return { ...row, position };
      });
      return placed.map(row => ({ ...row, siblings: counts.get(row.parent)! }));
    };
    const flat: Omit<VisibleNode, 'position' | 'siblings'>[] = [];
    for (const profile of [...props.profiles].sort((a, b) => groupName(a).localeCompare(groupName(b)) || a.label.localeCompare(b.label))) {
      function push(object: ObjectRef, level: number, parent?: string) {
        const key = objectKey(object);
        flat.push({ object, key, level, parent, title: level === 1 ? profile.label : object.name, profile });
        if (level === 1 && nodes[key]?.expanded) {
          const favorites = props.favorites?.filter(item => item.connectionId === profile.id && item.database === profile.database) ?? [];
          if (favorites.length) {
            const group = `favorites:${key}`;
            flat.push({ object, profile, key: group, parent: key, level: 2, title: favoritesLabel, favoriteGroup: true });
            if (!closedFavorites.includes(group)) for (const favorite of favorites) {
              const missing = props.missingFavorites?.has(objectKey(favorite));
              flat.push({ object: favorite, profile, key: `favorite:${objectKey(favorite)}`, parent: group, level: 3, favorite: true,
                title: `${favorite.schema}.${favorite.name}${missing ? ` · ${missingLabel}` : ''}` });
            }
          }
        }
        if (nodes[key]?.expanded) nodes[key].page?.objects.forEach(child => push(child, level + 1, key));
      }
      push(databaseRef(profile), 1);
    }
    const needle = filter.trim().toLowerCase();
    if (!needle) return number(flat);
    const visible = new Set<string>();
    const byKey = new Map(flat.map(row => [row.key, row]));
    for (const row of flat) {
      if (`${row.title} ${qualifiedName(row.object, engineOf(row.profile))}`.toLowerCase().includes(needle)) {
        let match: typeof row | undefined = row;
        while (match) { visible.add(match.key); match = match.parent ? byKey.get(match.parent) : undefined; }
      }
    }
    return number(flat.filter(row => visible.has(row.key)));
  }, [nodes, props.profiles, props.favorites, props.missingFavorites, closedFavorites, filter, favoritesLabel, missingLabel]);
  const currentIndex = Math.max(0, rows.findIndex(row => row.key === current));
  const roving = rows[currentIndex]?.key;
  const menuIndex = menu ? rows.findIndex(row => row.key === menu) : -1;
  const panel = () => tree.current?.closest<HTMLElement>('.explorer-panel') ?? null;
  const virtual = useVirtualizer({ count: rows.length, getScrollElement: panel, estimateSize: () => rowHeight, overscan: 10,
    getItemKey: index => rows[index].key, scrollMargin: treeTop, scrollPaddingStart: headingSpace, initialRect: { width: 260, height: 600 },
    // The row that owns the keyboard and the row with the open menu stay in the page wherever the tree scrolls.
    rangeExtractor: range => [...new Set([...defaultRangeExtractor(range), currentIndex, menuIndex])].filter(index => index >= 0 && index < rows.length).sort((a, b) => a - b) });

  const hasProfiles = props.profiles.length > 0;
  useLayoutEffect(() => {
    const scroller = panel();
    if (tree.current && scroller) setTreeTop(tree.current.getBoundingClientRect().top - scroller.getBoundingClientRect().top + scroller.scrollTop);
  }, [hasProfiles]);

  const previousNodes = useRef(nodes);
  useLayoutEffect(() => {
    const previous = previousNodes.current;
    previousNodes.current = nodes;
    const wrappers = tree.current?.querySelectorAll<HTMLElement>('.tree-node');
    if (!wrappers?.length) return;
    if (filter.trim()) {
      wrappers.forEach(wrapper => wrapper.classList.remove('tree-enter'));
      return;
    }
    const opened = new Set(Object.entries(nodes).filter(([key, node]) =>
      node.expanded && node.page && node.page.objects.length <= 50 &&
      (!previous[key]?.expanded || !previous[key]?.page)).map(([key]) => key));
    if (!opened.size) return;
    wrappers.forEach(wrapper => {
      if (opened.has(wrapper.dataset.parent ?? '')) wrapper.classList.add('tree-enter');
    });
  }, [nodes, filter]);

  function load(object: ObjectRef, refresh = false) {
    const key = objectKey(object);
    const request = ++sequence.current;
    setNodes(all => {
      const copy = refresh ? Object.fromEntries(Object.entries(all).filter(([, entry]) => !isInScope(object, entry.object))) : { ...all };
      copy[key] = { ...all[key], object, expanded: true, request, error: undefined, page: refresh ? undefined : all[key]?.page };
      return copy;
    });
    void ipc.listChildren(object, refresh).then(page => setNodes(all => {
      const previous = all[key];
      return previous?.request === request ? { ...all, [key]: { ...previous, request: undefined, page: withCatalogPage(previous.page, page) } } : all;
    })).catch(error => setNodes(all => {
      const previous = all[key];
      return previous?.request === request ? { ...all, [key]: { ...previous, request: undefined, error: errorMessage(error) } } : all;
    }));
  }

  function toggle(object: ObjectRef) {
    if (!expands(object)) return;
    const key = objectKey(object);
    const state = nodes[key];
    if (state?.expanded || state?.page) {
      setNodes(all => ({ ...all, [key]: { ...all[key], expanded: !all[key].expanded } }));
    } else load(object);
  }

  function focusDrawn(key: string) {
    const element = [...(tree.current?.querySelectorAll<HTMLElement>('[data-tree-key]') ?? [])].find(item => item.dataset.treeKey === key);
    element?.focus({ preventScroll: true });
    return !!element;
  }

  function focus(key: string) {
    setCurrent(key);
    const index = rows.findIndex(row => row.key === key);
    if (index >= 0) virtual.scrollToIndex(index);
    wantedFocus.current = focusDrawn(key) ? '' : key;
  }

  // A row far outside the view is drawn only after it becomes the current one.
  useLayoutEffect(() => { if (wantedFocus.current && focusDrawn(wantedFocus.current)) wantedFocus.current = ''; }, [current]);

  function openTool(row: VisibleNode, action: () => void) {
    focus(row.key);
    setMenu('');
    action();
  }

  function activate(row: VisibleNode) {
    if (row.favoriteGroup) { toggleFavorites(row.key); return; }
    if (row.favorite) { props.onOpenFavorite?.(row.object); return; }
    if (canPreview(row.object)) (props.onBrowse ?? props.onPreview)(row.object);
    else if (hasDefinition(row.object)) props.onDetails?.(row.object);
    else {
      if (row.level === 1) props.onActivate(row.profile.id);
      toggle(row.object);
    }
  }

  function toggleFavorites(key: string) {
    setClosedFavorites(values => values.includes(key) ? values.filter(value => value !== key) : [...values, key]);
  }

  function keyDown(event: KeyboardEvent<HTMLDivElement>, row: VisibleNode, index: number) {
    const key = event.key;
    if (row.favoriteGroup && ['ArrowLeft', 'ArrowRight', ' '].includes(key)) {
      event.preventDefault();
      const closed = closedFavorites.includes(row.key);
      if (key === ' ' || (key === 'ArrowRight' && closed) || (key === 'ArrowLeft' && !closed)) toggleFavorites(row.key);
      else if (key === 'ArrowLeft' && row.parent) focus(row.parent);
      else if (rows[index + 1]?.parent === row.key) focus(rows[index + 1].key);
      return;
    }
    if (row.favorite && ['ArrowRight', 'ArrowLeft', ' '].includes(key)) {
      event.preventDefault();
      if (key === 'ArrowLeft' && row.parent) focus(row.parent);
      return;
    }
    if (!ignoreShortcut(event.nativeEvent) && keyboardShortcut(event.nativeEvent) === debuggerShortcut() &&
      props.onDebug && canDebug(row)) {
      event.preventDefault();
      openTool(row, () => props.onDebug?.(row.object));
      return;
    }
    if (key === 'Escape' && menu) { event.preventDefault(); setMenu(''); focus(row.key); return; }
    if (key === 'ContextMenu' || (event.shiftKey && key === 'F10')) { event.preventDefault(); if (!row.favoriteGroup) setMenu(row.key); return; }
    if (!['ArrowDown', 'ArrowUp', 'ArrowRight', 'ArrowLeft', 'Home', 'End', 'Enter', ' '].includes(key)) return;
    event.preventDefault();
    if (key === 'Enter') { activate(row); return; }
    if (key === ' ') { toggle(row.object); return; }
    if (key === 'ArrowRight') {
      if (!nodes[row.key]?.expanded) toggle(row.object);
      else if (rows[index + 1]?.parent === row.key) focus(rows[index + 1].key);
      return;
    }
    if (key === 'ArrowLeft') {
      if (nodes[row.key]?.expanded) toggle(row.object);
      else if (row.parent) focus(row.parent);
      return;
    }
    const next = key === 'Home' ? 0 : key === 'End' ? rows.length - 1 : Math.max(0, Math.min(rows.length - 1, index + (key === 'ArrowUp' ? -1 : 1)));
    if (rows[next]) focus(rows[next].key);
  }

  function copy(object: ObjectRef) {
    const engine = engineOf(props.profiles.find(profile => profile.id === object.connectionId));
    void navigator.clipboard.writeText(qualifiedName(object, engine)).then(() => setNotice(t('Qualified name copied.'))).catch(error => setNotice(errorMessage(error)));
  }

  return <>
    <div className="explorer-heading"><h2>{t('Database explorer')}</h2><button className="icon-button" onClick={props.onOpenSearch} disabled={!props.profiles.length} aria-label={t('Find database object')} title={`${t('Find database object')}${props.searchShortcut ? ` (${props.searchShortcut})` : ''}`}><Search size={15} /></button><button className="icon-button" onClick={props.onAdd} disabled={!ipc.desktopAvailable} aria-label={t('New connection')} title={t('New connection')}><Plus size={16} /></button></div>
    {props.profiles.length ? <>
      <div className="tree-filter"><Search size={13} /><input value={filter} onChange={event => setFilter(event.target.value)} aria-label={t('Filter expanded tree')} placeholder={t('Filter expanded tree')} /></div>
      <div className="database-tree" ref={tree} role="tree" aria-label={t('Database objects')}>
        <div className="tree-rows" style={{ height: virtual.getTotalSize() }}>
        {virtual.getVirtualItems().map(({ index, start }) => {
          const row = rows[index];
          const node = nodes[row.key]; const Icon = row.favoriteGroup ? Folder : icons[row.object.kind];
          const canExpand = row.favoriteGroup || !row.favorite && expands(row.object);
          const expanded = row.favoriteGroup ? !closedFavorites.includes(row.key) : !!node?.expanded;
          const showGroup = row.level === 1 && props.profiles.some(profile => profile.group) && (index === 0 || groupName(rows[index - 1].profile) !== groupName(row.profile));
          return <div key={row.key} ref={virtual.measureElement} data-index={index} className="tree-slot" style={{ top: start - treeTop }}>
            {showGroup && <div aria-hidden="true" className="tree-feedback">{row.profile.group || t(ungrouped)}</div>}
            <div className="tree-node" data-parent={row.parent}
              onAnimationEnd={event => { if (event.target === event.currentTarget) event.currentTarget.classList.remove('tree-enter'); }}>
            <div className={`tree-item${row.key === current ? ' tree-current' : ''}${row.level === 1 && row.profile.id === props.activeId ? ' tree-source' : ''}`} role="treeitem" aria-level={row.level} aria-posinset={row.position} aria-setsize={row.siblings} aria-selected={row.key === roving} aria-expanded={canExpand ? expanded : undefined} tabIndex={row.key === roving ? 0 : -1} data-tree-key={row.key}
              aria-label={row.title} title={row.level === 1 ? (row.profile.sqlitePath ?? `${row.object.database} · ${row.profile.host}`) : qualifiedName(row.object, engineOf(row.profile))} style={{ paddingInlineStart: 7 + (row.level - 1) * 15 }}
              onFocus={() => setCurrent(row.key)} onKeyDown={event => keyDown(event, row, index)} onDoubleClick={() => { if (row.favorite || row.favoriteGroup) activate(row); else if (canPreview(row.object)) (props.onBrowse ?? props.onPreview)(row.object); }} onContextMenu={event => { event.preventDefault(); focus(row.key); if (!row.favoriteGroup) setMenu(row.key); }}>
              <button type="button" tabIndex={-1} aria-hidden="true" className="tree-chevron" disabled={!canExpand} onClick={() => { focus(row.key); if (row.favoriteGroup) toggleFavorites(row.key); else toggle(row.object); }}>{canExpand && <ChevronRight size={13} />}</button>
              <Icon size={15} className={`object-icon ${row.object.kind}`} />
              <span className="tree-label" onClick={() => { focus(row.key); if (row.level === 1) { props.onActivate(row.profile.id); if (!node?.expanded) toggle(row.object); } }}>
                {row.title}{row.level === 1 && <small>{engineNames[engineOf(row.profile)]} · {row.object.database}</small>}{row.object.dataType && <small>{row.object.dataType}</small>}
              </span>
              {node?.request && <LoaderCircle size={12} className="spin" aria-label={t('Loading objects')} />}
              {!row.favoriteGroup && <button className="icon-button tree-menu" type="button" tabIndex={-1} aria-label={`${t('Actions for')} ${row.title}`} onClick={() => setMenu(menu === row.key ? '' : row.key)}><MoreHorizontal size={15} /></button>}
            </div>
            {menu === row.key && <div className="tree-popup" role="group" aria-label={`${t('Actions for')} ${row.title}`} onKeyDown={event => { if (event.key === 'Escape') { setMenu(''); focus(row.key); } }}>
              {row.favorite ? <>
                <button autoFocus onClick={() => openTool(row, () => props.onOpenFavorite?.(row.object))}>{t('Open favorite')}</button>
                <button onClick={() => openTool(row, () => props.onFavorite?.(row.object, 'earlier'))}>{t('Move favorite up')}</button>
                <button onClick={() => openTool(row, () => props.onFavorite?.(row.object, 'later'))}>{t('Move favorite down')}</button>
                <button onClick={() => {
                  setMenu('');
                  const single = props.favorites?.filter(item => item.connectionId === row.profile.id).length === 1;
                  focus(single ? objectKey(databaseRef(row.profile)) : row.parent ?? row.key);
                  props.onFavorite?.(row.object, 'toggle');
                }}>{t('Remove favorite')}</button>
              </> : <>
              {canPreview(row.object) && props.onBrowse && <button autoFocus onClick={() => { props.onBrowse?.(row.object); setMenu(''); }}>{t('Open table data')}</button>}
              {canPreview(row.object) && <button autoFocus={!props.onBrowse} onClick={() => { props.onPreview(row.object); setMenu(''); }}>{t('Open data preview')}</button>}
              {hasDefinition(row.object) && props.onDetails && <button onClick={() => { props.onDetails?.(row.object); setMenu(''); }}>{t('Show object definition')}</button>}
              {canDebug(row) && props.onDebug && <button onClick={() => openTool(row, () => props.onDebug?.(row.object))}>{t('Debug PL/pgSQL')} <kbd>{shortcutLabel(debuggerShortcut())}</kbd></button>}
              {canPreview(row.object) && props.onDraft && <><button onClick={() => { props.onDraft?.(row.object, false); setMenu(''); }}>{t('Draft SELECT')}</button><button onClick={() => { props.onDraft?.(row.object, true); setMenu(''); }}>{t('Draft COUNT(*)')}</button></>}
              {(row.object.kind === 'schema' || row.object.kind === 'database') && props.onSchemaTools && <>
                <button onClick={() => openTool(row, () => props.onSchemaTools?.('diagram', row.object))}>{t('ER diagram')}</button>
                <button onClick={() => openTool(row, () => props.onSchemaTools?.('compare', row.object))}>{t('Compare schemas')}</button>
              </>}
              {(row.object.kind === 'table' || row.object.kind === 'schema') && props.onSchemaTools &&
                <button onClick={() => openTool(row, () => props.onSchemaTools?.('designer', row.object))}>{t('Table designer')}</button>}
              {row.object.kind === 'table' && props.onDataTools && <>
                <button onClick={() => openTool(row, () => props.onDataTools?.('compare', row.object))}>{t('Compare table data')}</button>
                {!row.profile.gridReadOnly && !row.profile.sqliteReadOnly && <button onClick={() => openTool(row, () => props.onDataTools?.('import', row.object))}>{t('Import data')}</button>}
                <button onClick={() => openTool(row, () => props.onDataTools?.('export', row.object))}>{t('Export full table CSV')}</button>
              </>}
              {row.object.kind === 'table' && props.onGenerate && <button onClick={() => openTool(row, () => props.onGenerate?.(row.object))}>{t('Generate SQL')}</button>}
              {(canPreview(row.object) || row.object.kind === 'function') && props.onFavorite && <button onClick={() => openTool(row, () => props.onFavorite?.(row.object, 'toggle'))}>
                {t(props.favorites?.some(object => objectKey(object) === objectKey(row.object)) ? 'Remove favorite' : 'Add favorite')}
              </button>}
              <button autoFocus={!canPreview(row.object)} onClick={() => { copy(row.object); setMenu(''); focus(row.key); }}><Copy size={13} />{t('Copy qualified name')}</button>
              {expands(row.object) && <button onClick={() => { load(row.object, true); setMenu(''); focus(row.key); }}><RefreshCw size={13} />{t('Refresh')}</button>}
              {row.level === 1 && <button onClick={() => { props.onEdit(row.profile); setMenu(''); }}>{t('Edit connection')}</button>}
              {row.level === 1 && <button onClick={() => openTool(row, () => props.onRemove(row.profile))}>{t('Remove connection…')}</button>}
              </>}
            </div>}
            {node?.expanded && node.error && <div className="tree-feedback notice-error" role="alert">{node.error} <button className="quiet-button" onClick={() => load(row.object, true)}>{t('Retry')}</button></div>}
            {node?.expanded && node.page?.objects.length === 0 && <div className="tree-feedback">{t('No visible objects')}</div>}
            </div>
          </div>;
        })}
        </div>
      </div>
      {!rows.length && <p className="tree-feedback">{t('No matches in the expanded tree.')}</p>}
    </> : <div className="source-empty"><span className="section-icon"><Database size={19} /></span><h3>{t('No connections yet')}</h3><p>{t(ipc.desktopAvailable ? 'Add a connection to browse database objects.' : 'Open the desktop app to connect to a database.')}</p><button className="quiet-button" disabled={!ipc.desktopAvailable} onClick={props.onAdd}><Plus size={14} />{t('New connection')}</button></div>}
    {notice && <p className="tree-feedback" role="status">{notice}</p>}
    {props.searchOpen && <ObjectFinder profiles={props.profiles} activeId={props.activeId} initialSearch={props.initialSearch} onClose={props.onCloseSearch} onPick={object => {
      if (canPreview(object)) (props.onBrowse ?? props.onPreview)(object);
      else if (hasDefinition(object)) props.onDetails?.(object);
      else if (object.kind === 'column') copy(object);
      else {
        const profile = props.profiles.find(item => item.id === object.connectionId);
        if (profile) { setFilter(''); load(databaseRef(profile)); load(object); setCurrent(objectKey(object)); }
      }
      props.onCloseSearch();
    }} />}
  </>;
});

function ObjectFinder({ profiles, activeId, initialSearch, onClose, onPick }: { profiles: ConnectionProfile[]; activeId?: string; initialSearch?: string; onClose: () => void; onPick: (object: ObjectRef) => void }) {
  const t = useMessage();
  const [query, setQuery] = useState(initialSearch ?? '');
  const [scope, setScope] = useState(activeId ?? '');
  const [schemas, setSchemas] = useState<ObjectRef[]>([]);
  const [schemaScope, setSchemaScope] = useState('');
  const [schemaObjects, setSchemaObjects] = useState<ObjectRef[]>([]);
  const [items, setItems] = useState<ObjectRef[]>([]);
  const [current, setCurrent] = useState(0);
  const [error, setError] = useState('');
  const dialog = useRef<HTMLDialogElement>(null);
  const previous = useRef<HTMLElement | null>(null);
  useEffect(() => {
    previous.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const element = dialog.current;
    if (element?.showModal) element.showModal(); else element?.setAttribute('open', '');
    element?.querySelector('input')?.focus();
    return () => { element?.close?.(); previous.current?.focus(); };
  }, []);
  useEffect(() => {
    const connection = profiles.find(profile => profile.id === scope);
    let live = true;
    if (connection) void ipc.listChildren(databaseRef(connection), false).then(result => { if (live) setSchemas(result.objects); }).catch(reason => { if (live) setError(errorMessage(reason)); });
    return () => { live = false; };
  }, [scope, profiles]);
  useEffect(() => {
    const schema = schemas.find(item => item.name === schemaScope && item.connectionId === scope);
    let live = true;
    if (schema) void ipc.listChildren(schema, false).then(result => { if (live) setSchemaObjects(result.objects); }).catch(reason => { if (live) setError(errorMessage(reason)); });
    return () => { live = false; };
  }, [schemas, schemaScope, scope]);
  useEffect(() => {
    let alive = true;
    const token = window.setTimeout(() => void ipc.searchObjects(scope ? [scope] : profiles.map(profile => profile.id), query).then(found => {
      if (!alive) return;
      const terms = query.toLowerCase().trim().split(/\s+/);
      const combined = schemaScope ? [...schemaObjects.filter(object => terms.every(term => qualifiedName(object).toLowerCase().includes(term))), ...found.filter(object => object.schema === schemaScope)] : found;
      setItems([...new Map(combined.map(object => [objectKey(object), object])).values()].slice(0, 100));
      setCurrent(0);
    }).catch(reason => { if (alive) setError(errorMessage(reason)); }), 80);
    return () => { alive = false; window.clearTimeout(token); };
  }, [query, scope, profiles, schemaScope, schemaObjects]);
  useEffect(() => { dialog.current?.querySelector('[aria-selected="true"]')?.scrollIntoView?.({ block: 'nearest' }); }, [current]);
  return <dialog className="palette object-finder" ref={dialog} aria-label={t('Find database object')} onCancel={event => { event.preventDefault(); onClose(); }}>
    <div className="palette-search"><Search size={16} /><input aria-label={t('Search database objects')} value={query} placeholder={t('Find schema, table, view or column')} onChange={event => { setQuery(event.target.value); setItems([]); }} onKeyDown={event => {
      if (event.nativeEvent.isComposing || event.keyCode === 229) return;
      if (event.key === 'ArrowDown' || event.key === 'ArrowUp') { event.preventDefault(); setCurrent(index => Math.max(0, Math.min(items.length - 1, index + (event.key === 'ArrowDown' ? 1 : -1)))); }
      if (event.key === 'Enter' && items[current]) { event.preventDefault(); onPick(items[current]); }
    }} /><button className="quiet-button" onClick={onClose}>{t('Close')} <kbd>Esc</kbd></button></div>
    <div className="finder-scope"><span>{t(schemaScope ? 'Selected schema' : 'Loaded catalog only')}</span><select aria-label={t('Search connection')} value={scope} onChange={event => { setScope(event.target.value); setSchemaScope(''); setSchemas([]); setSchemaObjects([]); setItems([]); setError(''); }}><option value="">{t('All connections')}</option>{profiles.map(profile => <option key={profile.id} value={profile.id}>{profile.label}</option>)}</select>
      {schemas.length > 0 && <select aria-label={t('Search schema')} value={schemaScope} onChange={event => { setSchemaScope(event.target.value); setSchemaObjects([]); setItems([]); setError(''); }}><option value="">{t('Loaded schemas')}</option>{schemas.map(schema => <option key={schema.name}>{schema.name}</option>)}</select>}</div>
    <div className="palette-list" role="listbox" aria-label={t('Matching database objects')}>
      {!items.length && <p>{error || t('No matches. Expand a schema to make its objects searchable.')}</p>}
      {items.map((object, index) => { const Icon = icons[object.kind]; const source = profiles.find(profile => profile.id === object.connectionId); return <button key={objectKey(object)} className="palette-action" role="option" aria-selected={index === current} onClick={() => onPick(object)}><span className="finder-match"><Icon size={15} />{qualifiedName(object, engineOf(source))}</span><small>{source?.label} · {object.kind}</small></button>; })}
    </div>
  </dialog>;
}
