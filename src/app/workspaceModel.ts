import type { ResultSnapshot } from '../features/results/compareResults';
import type { ResultState } from '../features/results/results';
import type { ExplainPlan, NewPlan, QueryParameterValues, SessionStatus, TxEvent, WorkspaceDraft, WorkspaceLayout, WorkspaceSnapshot } from '../ipc/contracts';

export interface ConsoleTab extends WorkspaceDraft {
  result: ResultState;
  pinned?: ResultSnapshot;
  resultId?: string;
  resultSource?: string;
  resultQuery?: { sql: string; profileId: string };
  /** Names the grid view. A refresh with the same columns keeps its filters, sorting and charts. */
  resultView?: string;
  issue?: { offset: number; message: string };
  preview?: boolean;
  restored?: boolean;
  diskRevision?: string;
  status?: SessionStatus;
  plan?: ExplainPlan;
  planSource?: Omit<NewPlan, 'plan'>;
  runningTool?: boolean;
  openingTool?: boolean;
  explaining?: boolean;
  comparing?: boolean;
  generatedBindings?: { connectionId: string; sql: string; values: QueryParameterValues };
  closedByCancel?: boolean;
  queryDeadline?: { runId: string; seconds: number; atMs: number };
  transaction?: { sessionId: string; events: TxEvent[]; lastFinishedAtMs: number; snoozeUntilMs?: number };
}

export const defaultLayout: WorkspaceLayout = { explorerWidth: 260, resultsHeight: 265, explorerHidden: false, theme: 'dark', density: 'normal' };

export function draftOf(tab: WorkspaceDraft): WorkspaceDraft {
  const { id, title, connectionId, savedText, text, eol, selection, path, preview, readOnly, table, referenceFilters } = tab;
  return { id, title, connectionId, savedText, text, eol, selection: { ...selection }, path, preview, readOnly, table, referenceFilters };
}

export function holdsWork(status: SessionStatus | undefined, hasSession: boolean, running: boolean) {
  return running || hasSession && (status === 'inTransaction' || status === 'failedTransaction' || status === 'unknown');
}

export function sameWorkspace(a: WorkspaceSnapshot | undefined, b: WorkspaceSnapshot) {
  return a?.activeId === b.activeId && a.tabs.length === b.tabs.length &&
    Object.entries(b.layout).every(([key, value]) => a.layout[key as keyof WorkspaceLayout] === value) &&
    b.tabs.every((right, index) => {
      const left = a.tabs[index];
      return left.id === right.id && left.title === right.title && left.connectionId === right.connectionId &&
        left.text === right.text && left.savedText === right.savedText && left.path === right.path && left.eol === right.eol && left.preview === right.preview && left.table === right.table && left.referenceFilters === right.referenceFilters &&
        !!left.readOnly === !!right.readOnly &&
        left.selection.anchorUtf16 === right.selection.anchorUtf16 && left.selection.focusUtf16 === right.selection.focusUtf16;
    });
}

export function workspaceWriter<T>(save: (snapshot: T) => Promise<void>) {
  let tail = Promise.resolve();
  return (snapshot: T) => {
    tail = tail.catch(() => {}).then(() => save(snapshot));
    return tail;
  };
}

export function normalizeLayout(layout: WorkspaceLayout): WorkspaceLayout {
  return { ...defaultLayout, ...layout, explorerWidth: Math.max(200, Math.min(400, layout.explorerWidth)),
    resultsHeight: Math.max(155, Math.min(480, layout.resultsHeight)) };
}
