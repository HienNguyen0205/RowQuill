import { useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties } from 'react';
import { useMessage } from '../../app/strings';
import { errorMessage, type ConnectionProfile } from '../../ipc/contracts';
import * as ipc from '../../ipc/client';
import { TableDialog } from '../table/EditDiff';
import { ChartView } from '../results/ChartView';
import { PivotView } from '../results/PivotView';
import { ResultGrid } from '../results/ResultGrid';
import type { Density, VisibleSlice } from '../results/gridModel';
import { readWidgetQueue, type DashboardChange, type DashboardModel, type GridRect, type PinRequest, type Widget } from './dashboard';
import { RefreshControls } from './RefreshControls';
import { readRefresh, refreshMustStop, useRefreshLoop, type RefreshPermission, type RefreshResult, type RefreshSource } from './refresh';
import './dashboard.css';

interface WidgetRead {
  result?: RefreshResult;
  at?: number;
  error?: unknown;
  failures?: number;
  running?: boolean;
  paused?: boolean;
}

function WidgetResult({ widget, result }: { widget: Widget; result: RefreshResult }) {
  const [density, setDensity] = useState<Density>('compact');
  const slice = useMemo<VisibleSlice>(() => {
    const key = (row: number, column: number) => `${row}:${column}`;
    const binary = new Set(result.binary.map(([row, column]) => key(row, column)));
    const masked = new Set(result.masked.map(([row, column]) => key(row, column)));
    const columns = result.columns.map((label, id) => ({ id, label }));
    return {
      rowIds: result.rows.map((_, id) => id),
      columnIds: columns.map(column => column.id),
      columns,
      cell: (row, column) => {
        const id = key(row, column);
        if (masked.has(id)) return { kind: 'masked' };
        if (binary.has(id)) return { kind: 'binary' };
        return result.rows[row][column] ?? null;
      },
      scope: 'loaded',
      truncated: result.truncated,
    };
  }, [result]);
  if (widget.view.kind === 'chart') return <ChartView slice={slice} spec={widget.view.spec} />;
  if (widget.view.kind === 'pivot') return <PivotView slice={slice} spec={widget.view.spec} />;
  return <ResultGrid columns={result.columns} rows={result.rows} binary={result.binary} masked={result.masked}
    truncated={result.truncated} running={false} density={density} onDensity={setDensity} insertDefaults={{ engine: widget.engine }} />;
}

function WidgetCard({ widget, read, profile, profiles, index, count, busy, onRun, onSave, onMove, onRemove, onRelink }: {
  widget: Widget;
  read?: WidgetRead;
  profile?: ConnectionProfile;
  profiles: ConnectionProfile[];
  index: number;
  count: number;
  busy: boolean;
  onRun(): void;
  onSave(name: string, gridRect: GridRect): void;
  onMove(index: number): void;
  onRemove(): void;
  onRelink(profileId: string): void;
}) {
  const t = useMessage();
  const [name, setName] = useState(widget.name);
  const [size, setSize] = useState(widget.gridRect);
  const [link, setLink] = useState('');
  const notLinked = !profile || widget.needsRelink;
  useEffect(() => { setName(widget.name); setSize(widget.gridRect); }, [widget.name, widget.gridRect]);
  const style = {
    '--widget-width': widget.gridRect.width,
    '--widget-height': widget.gridRect.height,
  } as CSSProperties;
  return <article className="dashboard-widget" style={style} aria-label={widget.name}>
    <header>
      <h3>{widget.name}</h3>
      <span>{profile ? `${profile.label} · ${t(profile.environment[0].toUpperCase() + profile.environment.slice(1))}` : t('Missing connection')}</span>
      <button className="quiet-button" disabled={notLinked || busy} onClick={onRun}>{t('Refresh widget')}</button>
    </header>
    <div className="dashboard-widget-status" role="status">
      {notLinked && t('Relink this widget to a verified connection.')}
      {read?.running && <span>{t('Refreshing…')}</span>}
      {read?.at !== undefined && <span>{t('Last refresh {time}').replace('{time}', new Date(read.at).toLocaleString())}</span>}
      {!!read?.error && <span className="notice-warning">{errorMessage(read.error)} {read.result && t('Showing the last successful result.')}</span>}
      {read?.paused && <span>{t('Refresh paused')}</span>}
    </div>
    <div className="dashboard-widget-content">
      {read?.result && !notLinked ? <WidgetResult widget={widget} result={read.result} />
        : <p>{t('Refresh to load data.')}</p>}
    </div>
    <details>
      <summary>{t('Widget settings')}</summary>
      <div className="dashboard-widget-settings">
        <label>{t('Widget name')} <input value={name} maxLength={100} onChange={event => setName(event.target.value)} /></label>
        <label>{t('Width')} <select value={size.width} onChange={event => setSize({ ...size, width: Number(event.target.value) })}>
          {[1, 2].map(value => <option key={value}>{value}</option>)}
        </select></label>
        <label>{t('Height')} <select value={size.height} onChange={event => setSize({ ...size, height: Number(event.target.value) })}>
          {[1, 2, 3, 4].map(value => <option key={value}>{value}</option>)}
        </select></label>
        <button className="quiet-button" disabled={busy || !name.trim()} onClick={() => onSave(name, size)}>{t('Save widget')}</button>
        <button className="quiet-button" disabled={busy || index === 0} onClick={() => onMove(index - 1)}>{t('Move widget earlier')}</button>
        <button className="quiet-button" disabled={busy || index === count - 1} onClick={() => onMove(index + 1)}>{t('Move widget later')}</button>
        <label>{t('Link connection')} <select value={link} onChange={event => setLink(event.target.value)}>
          <option value="">{t('Choose a connection')}</option>
          {profiles.filter(item => (item.engine ?? 'postgres') === widget.engine).map(item =>
            <option key={item.id} value={item.id}>{item.label}</option>)}
        </select></label>
        <button className="quiet-button" disabled={busy || !link} onClick={() => onRelink(link)}>{t('Relink widget')}</button>
        <button className="quiet-button" disabled={busy} onClick={onRemove}>{t('Remove widget')}</button>
      </div>
    </details>
  </article>;
}

export default function DashboardView({ profiles, policyVersions, pin: requestedPin, onClose }: {
  profiles: ConnectionProfile[];
  policyVersions: Readonly<Record<string, number>>;
  pin?: PinRequest;
  onClose(): void;
}) {
  const t = useMessage();
  const [dashboards, setDashboards] = useState<DashboardModel[]>([]);
  const [activeId, setActiveId] = useState('');
  const [pin, setPin] = useState(requestedPin);
  const [name, setName] = useState('');
  const [newName, setNewName] = useState('');
  const [saving, setSaving] = useState(false);
  const [loading, setLoading] = useState(true);
  const [failure, setFailure] = useState<unknown>();
  const [confirmDelete, setConfirmDelete] = useState(false);
  const currentReads = useRef<Record<string, WidgetRead>>({});
  const [reads, setReads] = useState(currentReads.current);
  const dashboard = dashboards.find(item => item.id === activeId) ?? dashboards[0];
  const linked = dashboard?.widgets.filter(widget => !widget.needsRelink && profiles.some(profile => profile.id === widget.profileId)) ?? [];
  const boundProfiles = profiles.filter(profile => linked.some(widget => widget.profileId === profile.id));
  const { loop, state } = useRefreshLoop(JSON.stringify([dashboard?.id, boundProfiles]));
  const active = state.phase === 'running' || state.phase === 'waiting';
  const production = linked.some(widget => profiles.some(profile => profile.id === widget.profileId && profile.environment === 'production'));

  useEffect(() => {
    let live = true;
    void ipc.dashboards().then(items => { if (live) setDashboards(items); })
      .catch(error => { if (live) setFailure(error); })
      .finally(() => { if (live) setLoading(false); });
    return () => { live = false; };
  }, [policyVersions]);

  const priorPolicy = useRef(policyVersions);
  useLayoutEffect(() => {
    if (priorPolicy.current === policyVersions) return;
    const changed = new Set(Object.keys(policyVersions).filter(id => priorPolicy.current[id] !== policyVersions[id]));
    priorPolicy.current = policyVersions;
    loop.stop();
    const affected = new Set(dashboards.flatMap(item => item.widgets.filter(widget => changed.has(widget.profileId)).map(widget => widget.id)));
    currentReads.current = Object.fromEntries(Object.entries(currentReads.current).filter(([id]) => !affected.has(id)));
    setReads(currentReads.current);
  }, [dashboards, loop, policyVersions]);

  useEffect(() => {
    setName(dashboard?.name ?? '');
    setConfirmDelete(false);
  }, [dashboard?.id, dashboard?.name]);

  function changeRead(id: string, update: (read: WidgetRead) => WidgetRead) {
    currentReads.current = { ...currentReads.current, [id]: update(currentReads.current[id] ?? {}) };
    setReads(currentReads.current);
  }

  async function mutate(change: DashboardChange) {
    loop.stop();
    setSaving(true);
    setFailure(undefined);
    try {
      const items = await ipc.dashboards(change);
      setDashboards(items);
      if (change.kind === 'create') {
        setActiveId(items.find(item => !dashboards.some(old => old.id === item.id))?.id ?? items[0]?.id ?? '');
        setNewName('');
      }
      if (change.kind === 'addWidget') setPin(undefined);
      if (change.kind === 'relinkWidget' || change.kind === 'removeWidget') {
        const next = { ...currentReads.current };
        delete next[change.widgetId];
        currentReads.current = next;
        setReads(next);
      }
      setConfirmDelete(false);
    } catch (error) {
      setFailure(error);
    } finally {
      setSaving(false);
    }
  }

  function start(widgets: Widget[], interval?: number) {
    const permissions = new Map<string, RefreshPermission>();
    for (const widget of widgets) changeRead(widget.id, previous => ({ ...previous, paused: false, failures: 0, error: undefined }));
    loop.start(async signal => {
      await readWidgetQueue(widgets, signal, async widget => {
        const current = currentReads.current[widget.id];
        if (signal.aborted || current?.paused) return;
        changeRead(widget.id, previous => ({ ...previous, running: true }));
        const source: RefreshSource = { kind: 'widget', widgetId: widget.id };
        try {
          let permission = permissions.get(widget.id);
          if (!permission) {
            permission = await ipc.prepareRefresh(source, interval);
            permissions.set(widget.id, permission);
          }
          if (signal.aborted) return;
          const { result } = await readRefresh(source, permission, signal, interval);
          if (!signal.aborted) changeRead(widget.id, () => ({ result, at: Date.now() }));
        } catch (error) {
          if (signal.aborted) return;
          changeRead(widget.id, previous => {
            const failures = (previous.failures ?? 0) + 1;
            return { ...previous, failures, error, paused: failures >= 3 || refreshMustStop(error) };
          });
        } finally {
          if (currentReads.current[widget.id]?.running) changeRead(widget.id, previous => ({ ...previous, running: false }));
        }
      });
      if (interval !== undefined && widgets.every(widget => currentReads.current[widget.id]?.paused)) loop.stop('paused');
    }, interval);
  }

  const revision = dashboard && { id: dashboard.id, revision: dashboard.revision };
  const full = (dashboard?.widgets.length ?? 0) >= 12;
  return <TableDialog title="Dashboards" className="dashboard-dialog" onClose={onClose}>
    <div className="table-dialog-content dashboard-panel">
      <div className="dashboard-selector">
        <label>{t('Dashboard')} <select value={dashboard?.id ?? ''} disabled={saving} onChange={event => setActiveId(event.target.value)}>
          {!dashboards.length && <option value="">{t('No dashboards yet')}</option>}
          {dashboards.map(item => <option key={item.id} value={item.id}>{item.name}</option>)}
        </select></label>
        <form onSubmit={event => { event.preventDefault(); void mutate({ kind: 'create', name: newName }); }}>
          <label>{t('New dashboard name')} <input value={newName} maxLength={100} onChange={event => setNewName(event.target.value)} /></label>
          <button className="quiet-button" disabled={loading || saving || !newName.trim()}>{t('Create dashboard')}</button>
        </form>
      </div>
      {pin && <div className="dashboard-pin">
        <p>{t('Dashboard widgets save the SELECT on this device. Remove sensitive literals before saving.')}</p>
        <button className="quiet-button" disabled={!revision || saving || full} onClick={() => {
          if (revision) void mutate({ ...revision, ...pin, kind: 'addWidget' });
        }}>{t('Save pinned widget')}</button>
        <button className="quiet-button" onClick={() => setPin(undefined)}>{t('Cancel pin')}</button>
        {full && <p role="status">{t('A dashboard can have up to 12 widgets.')}</p>}
      </div>}
      {loading && <p role="status">{t('Loading dashboards…')}</p>}
      {!!failure && <p className="notice-error" role="alert">{errorMessage(failure)}</p>}
      {dashboard && revision && <>
        <div className="dashboard-selector">
          <form onSubmit={event => { event.preventDefault(); void mutate({ ...revision, kind: 'rename', name }); }}>
            <label>{t('Dashboard name')} <input value={name} maxLength={100} onChange={event => setName(event.target.value)} /></label>
            <button className="quiet-button" disabled={saving || !name.trim() || name === dashboard.name}>{t('Rename dashboard')}</button>
          </form>
          <button className="quiet-button" disabled={saving} onClick={() => setConfirmDelete(!confirmDelete)}>{t('Delete dashboard')}</button>
          {confirmDelete && <button className="quiet-button" disabled={saving} onClick={() => void mutate({ ...revision, kind: 'delete' })}>{t('Confirm dashboard deletion')}</button>}
        </div>
        <RefreshControls enabled={!saving && linked.length > 0} production={production} state={state}
          runLabel="Refresh all widgets"
          onStart={seconds => start(linked, seconds)} onRun={() => { if (state.phase === 'waiting') loop.runNow(); else start(linked); }}
          onPause={() => loop.stop('paused')} onStop={() => loop.stop()} />
        <div className="dashboard-widgets">
          {dashboard.widgets.map((widget, index) => <WidgetCard key={widget.id}
            widget={widget} read={reads[widget.id]} profile={profiles.find(profile => profile.id === widget.profileId)} profiles={profiles}
            index={index} count={dashboard.widgets.length} busy={saving || active}
            onRun={() => start([widget])}
            onSave={(name, gridRect) => void mutate({ ...revision, kind: 'editWidget', widgetId: widget.id, name, gridRect })}
            onMove={position => void mutate({ ...revision, kind: 'moveWidget', widgetId: widget.id, position })}
            onRemove={() => void mutate({ ...revision, kind: 'removeWidget', widgetId: widget.id })}
            onRelink={profileId => void mutate({ ...revision, kind: 'relinkWidget', widgetId: widget.id, profileId })} />)}
        </div>
        {!dashboard.widgets.length && <p>{t('Pin a query result to add a widget.')}</p>}
      </>}
    </div>
  </TableDialog>;
}
