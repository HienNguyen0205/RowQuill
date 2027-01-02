import type { Engine } from '../../ipc/contracts';
import type { ChartSpec } from '../results/chartData';
import type { PivotSpec } from '../results/pivot';

export type WidgetView = { kind: 'table' } | { kind: 'chart'; spec: ChartSpec } | { kind: 'pivot'; spec: PivotSpec };
export interface GridRect { width: number; height: number }
export interface Widget {
  id: string;
  name: string;
  profileId: string;
  engine: Engine;
  view: WidgetView;
  gridRect: GridRect;
  needsRelink: boolean;
}
export interface DashboardModel {
  id: string;
  name: string;
  revision: number;
  widgets: Widget[];
}
export interface PinRequest { name: string; profileId: string; sql: string; view: WidgetView }
type ChangeAtRevision = { id: string; revision: number };
export type DashboardChange = { kind: 'create'; name: string } | (ChangeAtRevision & (
  { kind: 'rename'; name: string } | { kind: 'delete' } | ({ kind: 'addWidget' } & PinRequest)
  | { kind: 'editWidget'; widgetId: string; name: string; gridRect: GridRect }
  | { kind: 'moveWidget'; widgetId: string; position: number }
  | { kind: 'removeWidget'; widgetId: string }
  | { kind: 'relinkWidget'; widgetId: string; profileId: string }
));

export function readyWidgets<T extends { profileId: string }>(queue: readonly T[], active: readonly T[]): T[] {
  const taken = new Set(active.map(widget => widget.profileId));
  const ready: T[] = [];
  for (const widget of queue) {
    if (active.length + ready.length >= 2) break;
    if (!taken.has(widget.profileId)) {
      ready.push(widget);
      taken.add(widget.profileId);
    }
  }
  return ready;
}

export async function readWidgetQueue<T extends { profileId: string }>(
  widgets: readonly T[], signal: AbortSignal, read: (widget: T) => Promise<void>,
) {
  const queued = [...widgets];
  const active = new Map<T, Promise<void>>();
  while ((queued.length && !signal.aborted) || active.size) {
    if (!signal.aborted) for (const widget of readyWidgets(queued, [...active.keys()])) {
      queued.splice(queued.indexOf(widget), 1);
      active.set(widget, Promise.resolve().then(() => read(widget)).catch(() => {}).finally(() => active.delete(widget)));
    }
    await Promise.race(active.values());
  }
}
