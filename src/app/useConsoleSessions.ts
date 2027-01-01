import { useEffect, useRef, useState } from 'react';
import { updateResult, emptyResult } from '../features/results/results';
import { generatedKeyKind } from '../features/editor/QueryParametersDialog';
import * as ipc from '../ipc/client';
import { engineOf } from '../features/connections/connections';
import { errorMessage, type AppError, type ConnectionProfile, type ExplainMode, type ProductionQueryRisk, type QueryEvent, type QueryMode, type QueryParameterValue, type QueryParameterValues, type SessionStatus, type StatementSpan, type TransactionAction } from '../ipc/contracts';
import { holdsWork as statusHoldsWork, type ConsoleTab } from './workspaceModel';

interface ActiveRun { id: string; started: boolean; cancelled: boolean; closed?: boolean }
interface ToolRun { opening: boolean }
interface ParameterPrompt { names: string[]; remember: boolean; initial: ReadonlyMap<string, QueryParameterValue>; scope: import('../ipc/contracts').PresetScope }
const parameterKey = (id: string) => `rowquill.query-parameters.${id}`;

/** ?1 means something different in every statement, so its value is stored for this SQL only. */
function storedName(name: string, sql: string) {
  if (!name.startsWith('?')) return name;
  let hash = 0;
  for (let index = 0; index < sql.length; index++) hash = Math.imul(hash, 31) + sql.charCodeAt(index) | 0;
  return `${name}#${hash}`;
}

function rememberedParameters(id: string): Map<string, QueryParameterValue> {
  try {
    const stored = JSON.parse(localStorage.getItem(parameterKey(id)) ?? '{}') as QueryParameterValues;
    return new Map(Object.entries(stored).filter(([, entry]) => entry?.kind === 'null' ||
      ['auto', 'text', 'number'].includes(entry?.kind) && 'value' in entry && typeof entry.value === 'string'));
  } catch { return new Map(); }
}

const riskLabels: Record<ProductionQueryRisk, string> = {
  updateWithoutWhere: 'UPDATE without WHERE',
  deleteWithoutWhere: 'DELETE without WHERE',
  drop: 'DROP',
  truncate: 'TRUNCATE',
  unverified: 'SQL could not be checked for destructive statements',
};

const errorCode = (error: unknown) => error && typeof error === 'object' && 'code' in error ? String(error.code) : undefined;

export function useConsoleSessions({ profiles, currentTab, changeTab, notify, t }: {
  profiles: ConnectionProfile[];
  currentTab(id: string): ConsoleTab | undefined;
  changeTab(id: string, update: (tab: ConsoleTab) => ConsoleTab): void;
  notify(message: string): void;
  t(message: string): string;
}) {
  const sessions = useRef(new Map<string, string>());
  const runs = useRef(new Map<string, ActiveRun>());
  const sessionTools = useRef(new Map<string, ToolRun>());
  // Tabs whose session is reading a plan. Once its session is open, that is the only console tool that can be stopped.
  const explaining = useRef(new Set<string>());
  const [explainPrompt, setExplainPrompt] = useState<{ tab: ConsoleTab; sql: string }>();
  const [parameterPrompt, setParameterPrompt] = useState<ParameterPrompt>();
  const pendingParameters = useRef<{ tabId: string; connectionId: string; sql: string; resolve(values: QueryParameterValues | null): void }>(undefined);
  // Keyed by tab so close(id) can drop the entry.
  const acknowledgements = useRef(new Map<string, { resultId: string; batch: number }>());

  useEffect(() => {
    if (!ipc.desktopAvailable) return;
    let active = true;
    const timer = window.setInterval(() => {
      for (const [tabId, sessionId] of sessions.current) {
        if (runs.current.has(tabId) || sessionTools.current.has(tabId)) continue;
        void ipc.sessionAlive(sessionId).then(alive => {
          if (!active || alive || sessions.current.get(tabId) !== sessionId || runs.current.has(tabId) || sessionTools.current.has(tabId)) return;
          sessions.current.delete(tabId);
          changeTab(tabId, item => ({ ...item, status: 'disconnected', closedByCancel: false }));
        }).catch(() => {});
      }
    }, 4000);
    return () => { active = false; window.clearInterval(timer); };
  }, []);

  function acknowledge(tabs: ConsoleTab[]) {
    for (const item of tabs) {
      if (!item.resultId || item.result.batchSeq === undefined) continue;
      const acked = acknowledgements.current.get(item.id);
      const last = acked?.resultId === item.resultId ? acked.batch : -1;
      for (let batch = last + 1; batch <= item.result.batchSeq; batch++) {
        void ipc.ackRows(item.resultId, batch).catch(error => notify(errorMessage(error)));
      }
      acknowledgements.current.set(item.id, { resultId: item.resultId, batch: item.result.batchSeq });
    }
  }

  function hasSession(id: string) { return sessions.current.has(id); }
  function isQuerying(id: string) { return runs.current.has(id); }
  // App's window-close handler keeps the first render's hook, so isToolRunning, isToolStoppable, isExplaining, holdsWork and stopAll may read only refs and arguments.
  function isToolRunning(id: string) { return sessionTools.current.has(id); }
  function isExplaining(id: string) { return explaining.current.has(id); }
  function isToolStoppable(id: string) { return isExplaining(id) || !!sessionTools.current.get(id)?.opening; }
  function isBusy(id: string) { return isQuerying(id) || isToolRunning(id); }
  function holdsWork(tab: ConsoleTab) { return statusHoldsWork(tab.status, hasSession(tab.id), isQuerying(tab.id) || isExplaining(tab.id)); }

  function liveStatuses(ids: string[]): Promise<SessionStatus[]> {
    const live = ids.flatMap(id => {
      const session = sessions.current.get(id);
      return session ? [session] : [];
    });
    return Promise.all(live.map(ipc.transactionStatus));
  }

  function forgetSession(id: string) {
    const current = sessions.current.get(id);
    sessions.current.delete(id);
    if (current) void ipc.closeSession(current).catch(error => notify(errorMessage(error)));
    changeTab(id, item => ({ ...item, status: undefined, closedByCancel: false }));
  }

  function close(id: string) {
    const run = runs.current.get(id);
    if (run) run.closed = true;
    runs.current.delete(id);
    explaining.current.delete(id);
    sessionTools.current.delete(id);
    if (pendingParameters.current?.tabId === id) finishParameters(null);
    acknowledgements.current.delete(id);
    forgetSession(id);
  }

  async function requestParameters(profile: ConnectionProfile, tabId: string, sql: string, active: () => boolean) {
    if (!/(?:^|[^:]):[a-z_]|\?/i.test(sql)) return undefined;
    const names = await ipc.queryParameterNames(sql, engineOf(profile));
    if (!active()) return null;
    if (!names.length) return undefined;
    if (pendingParameters.current) return null;
    return new Promise<QueryParameterValues | null>(resolve => {
      pendingParameters.current = { tabId, connectionId: profile.id, sql, resolve };
      const stored = rememberedParameters(profile.id);
      const generated = currentTab(tabId)?.generatedBindings;
      const seeded = generated?.connectionId === profile.id && generated.sql.trim() === sql.trim() ? generated.values : undefined;
      const initial = new Map(names.flatMap(name => {
        const value = seeded ? seeded[name] : generatedKeyKind(name) ? undefined : stored.get(storedName(name, sql));
        return value ? [[name, value] as const] : [];
      }));
      // Query history skips SQL that mentions a password, so its values are not stored by default either.
      setParameterPrompt({ names, remember: !seeded && !/password|identified|secret|access_token|api_key/i.test(sql), initial, scope: { expected: profile, sql } });
    });
  }

  function finishParameters(values: QueryParameterValues | null, remember = false) {
    const prompt = pendingParameters.current;
    if (!prompt) return;
    pendingParameters.current = undefined;
    setParameterPrompt(undefined);
    if (values) {
      const stored = rememberedParameters(prompt.connectionId);
      for (const [name, value] of Object.entries(values)) {
        const key = storedName(name, prompt.sql);
        stored.delete(key);
        if (remember && !generatedKeyKind(name)) stored.set(key, value);
      }
      try {
        // Keep the most recently submitted values if many SQL files share a connection.
        localStorage.setItem(parameterKey(prompt.connectionId), JSON.stringify(Object.fromEntries([...stored].slice(-100))));
      } catch { notify(t('Could not save query parameter values on this device.')); }
    }
    prompt.resolve(values);
  }

  function forgetParameters(connectionId: string) {
    try { localStorage.removeItem(parameterKey(connectionId)); } catch { /* Storage is unavailable. */ }
  }

  async function run(requested: ConsoleTab, mode: QueryMode = 'statement') {
    const profile = profiles.find(item => item.id === requested.connectionId);
    if (!ipc.desktopAvailable || !profile || requested.table || !requested.text.trim() || runs.current.has(requested.id) || sessionTools.current.has(requested.id)) return;
    const context: ActiveRun = { id: crypto.randomUUID(), started: false, cancelled: false };
    const snapshot = { ...requested };
    const source = `${profile.label} / ${profile.database}`;
    runs.current.set(snapshot.id, context);

    function handle(event: QueryEvent, span: StatementSpan) {
      if (event.runId !== context.id || runs.current.get(snapshot.id) !== context) return;
      if (event.type === 'finished') {
        runs.current.delete(snapshot.id);
        if (event.sessionClosed) sessions.current.delete(snapshot.id);
      }
      changeTab(snapshot.id, item => {
        if (item.resultId !== event.runId) return item;
        const result = updateResult(item.result, event);
        const offset = event.type === 'finished' ? event.error?.sqlPosition : undefined;
        return { ...item, result, closedByCancel: event.type === 'finished' && event.status === 'cancelled' && !event.error && event.sessionClosed, status: event.type === 'finished' ? event.sessionStatus ?? (event.sessionClosed ? 'disconnected' : 'idle') : item.status, issue: offset !== undefined && snapshot.text === item.text
          ? { offset: span.startUtf16 + offset, message: result.error!.message } : item.issue };
      });
    }

    function abandoned() { return runs.current.get(snapshot.id) !== context || context.cancelled; }
    function withdraw() {
      runs.current.delete(snapshot.id);
      changeTab(snapshot.id, item => ({ ...item, result: snapshot.result }));
    }
    async function ensureSession(connectionId: string) {
      const live = sessions.current.get(snapshot.id);
      if (live) return live;
      const session = await ipc.openSession(connectionId, snapshot.preview, snapshot.readOnly);
      if (abandoned()) { await ipc.closeSession(session); return undefined; }
      sessions.current.set(snapshot.id, session);
      return session;
    }
    async function findStatement({ id: connectionId, engine }: ConnectionProfile): Promise<StatementSpan | undefined> {
      const resolve = (session?: string) => ipc.resolveStatement(snapshot.text, snapshot.selection, engine ?? 'postgres', session);
      const live = sessions.current.get(snapshot.id);
      try { return await resolve(live); }
      catch (error) {
        if (live || engine !== 'mysql' || errorCode(error) !== 'ambiguous_statement' || abandoned()) throw error;
      }
      // sql_mode decides what a backslash means, so ask the session itself.
      changeTab(snapshot.id, item => ({ ...item, result: { ...emptyResult, status: 'running' } }));
      const session = await ensureSession(connectionId);
      return session ? await resolve(session) : undefined;
    }
    try {
      const span = mode === 'script' ? { startUtf16: 0, endUtf16: snapshot.text.length } : await findStatement(profile);
      if (abandoned() || !span) return;
      const sql = snapshot.text.slice(span.startUtf16, span.endUtf16);
      const parameters = await requestParameters(profile, snapshot.id, sql, () => !abandoned());
      if (abandoned()) return;
      if (parameters === null) { withdraw(); return; }
      const risks = await queryRisks(profile, snapshot, sql, parameters);
      if (abandoned()) return;
      if (risks.length && !confirmProduction(source, risks)) { withdraw(); return; }
      acknowledgements.current.delete(snapshot.id);
      changeTab(snapshot.id, item => ({ ...item, result: { ...emptyResult, status: 'running' }, closedByCancel: false, resultId: context.id, resultSource: source, issue: undefined, plan: undefined, planSource: undefined }));
      const session = await ensureSession(profile.id);
      if (!session) return;
      context.started = true;
      await ipc.startQuery(session, context.id, snapshot.id, sql, event => handle(event, span), mode, risks.length > 0, parameters);
      if (context.closed) { await ipc.releaseResult(snapshot.id); return; }
      if (context.cancelled && runs.current.get(snapshot.id) === context) await ipc.cancelQuery(context.id);
    } catch (error) {
      if (runs.current.get(snapshot.id) !== context) return;
      runs.current.delete(snapshot.id);
      const issue: AppError = error && typeof error === 'object' && 'code' in error ? error as AppError : { code: 'query', message: errorMessage(error), retryable: true };
      if (issue.code === 'session_closed') sessions.current.delete(snapshot.id);
      changeTab(snapshot.id, item => ({ ...item, result: { ...emptyResult, status: 'failed', error: issue } }));
    } finally {
      if (context.cancelled && !context.started && runs.current.get(snapshot.id) === context) {
        runs.current.delete(snapshot.id);
        changeTab(snapshot.id, item => ({ ...item, result: { ...emptyResult, status: 'cancelled' }, closedByCancel: snapshot.closedByCancel }));
      }
    }
  }

  function queryRisks(profile: ConnectionProfile, tab: ConsoleTab, sql: string, parameters?: QueryParameterValues): Promise<ProductionQueryRisk[]> {
    if (profile.environment === 'production' && !tab.readOnly && !tab.preview) return ipc.productionQueryRisks(profile.id, sql, parameters);
    return Promise.resolve([]);
  }

  function confirmProduction(source: string, risks: ProductionQueryRisk[]) {
    return window.confirm(`${t('Run this SQL on production?')}\n\n${source}\n${risks.map(risk => t(riskLabels[risk])).join('\n')}`);
  }

  function endTool(id: string) {
    sessionTools.current.delete(id);
    changeTab(id, item => ({ ...item, runningTool: false, openingTool: false }));
  }

  async function consoleTool(requested: ConsoleTab, useSession: (sessionId: string) => Promise<void>, openIfMissing = true, prepare?: (active: () => boolean) => Promise<boolean>) {
    if (!requested.connectionId || runs.current.has(requested.id) || sessionTools.current.has(requested.id)) return;
    const tool: ToolRun = { opening: true };
    const active = () => sessionTools.current.get(requested.id) === tool;
    sessionTools.current.set(requested.id, tool);
    changeTab(requested.id, item => ({ ...item, runningTool: true, openingTool: true }));
    notify('');
    try {
      if (prepare && (!await prepare(active) || !active())) return;
      let sessionId = sessions.current.get(requested.id);
      if (!sessionId) {
        if (!openIfMissing) { notify(t('This transaction session is no longer available.')); return; }
        sessionId = await ipc.openSession(requested.connectionId, requested.preview, requested.readOnly);
        if (!active()) { await ipc.closeSession(sessionId); return; }
        sessions.current.set(requested.id, sessionId);
        changeTab(requested.id, item => ({ ...item, closedByCancel: false }));
      }
      tool.opening = false;
      changeTab(requested.id, item => ({ ...item, openingTool: false }));
      await useSession(sessionId);
    } catch (error) {
      // Stopping the tool or closing its tab leaves nobody to tell.
      if (!active()) return;
      if (['session_closed', 'explain_timeout', 'explain_cancelled', 'explain_connection'].includes(errorCode(error) ?? '')) {
        forgetSession(requested.id);
        changeTab(requested.id, item => ({ ...item, status: 'disconnected', closedByCancel: false }));
      }
      notify(errorMessage(error));
    } finally { if (active()) endTool(requested.id); }
  }

  async function transaction(requested: ConsoleTab, action: TransactionAction) {
    if (action !== 'begin' && !sessions.current.has(requested.id)) { notify(t('This transaction session is no longer available.')); return; }
    let confirmed = false;
    if (action === 'commit' && requested.status === 'unknown') {
      if (!window.confirm(t('The transaction state could not be verified. Send COMMIT to PostgreSQL?'))) return;
      confirmed = true;
    }
    await consoleTool(requested, async sessionId => {
      let outcome;
      try { outcome = await ipc.transactionAction(sessionId, action, confirmed); }
      catch (error) {
        if (action !== 'commit' || errorCode(error) !== 'transaction_unknown') throw error;
        changeTab(requested.id, item => ({ ...item, status: 'unknown' }));
        if (!window.confirm(t('The transaction state could not be verified. Send COMMIT to PostgreSQL?'))) return;
        outcome = await ipc.transactionAction(sessionId, action, true);
      }
      if (outcome.sessionClosed) sessions.current.delete(requested.id);
      changeTab(requested.id, item => ({ ...item, status: outcome.status }));
      if (outcome.error) notify(errorMessage(outcome.error));
    }, action === 'begin');
  }

  function explain(requested: ConsoleTab, sql: string, mode: ExplainMode, confirmed = false) {
    const profile = profiles.find(item => item.id === requested.connectionId);
    if (!profile) return;
    let parameters: QueryParameterValues | undefined;
    let dangerConfirmed = false;
    void consoleTool(requested, async sessionId => {
      explaining.current.add(requested.id);
      changeTab(requested.id, item => ({ ...item, explaining: true }));
      try {
        const plan = await ipc.explainQuery(sessionId, sql, mode, confirmed, dangerConfirmed, parameters);
        const planSource = { sql, connectionId: profile.id, connectionLabel: profile.label, engine: engineOf(profile) };
        changeTab(requested.id, item => item.connectionId === profile.id ? { ...item, plan, planSource, status: plan.sessionStatus } : item);
      } catch (error) {
        // Closing the tab stopped this plan, so there is nobody to tell.
        if (!isExplaining(requested.id)) return;
        const status = await ipc.transactionStatus(sessionId).catch(() => 'unknown' as const);
        if (status === 'disconnected') sessions.current.delete(requested.id);
        changeTab(requested.id, item => ({ ...item, status }));
        throw error;
      } finally {
        explaining.current.delete(requested.id);
        changeTab(requested.id, item => ({ ...item, explaining: false }));
      }
    }, true, async active => {
      const values = await requestParameters(profile, requested.id, sql, active);
      if (values === null) return false;
      parameters = values;
      const risks = mode === 'analyze' ? await queryRisks(profile, requested, sql, parameters) : [];
      if (!active()) return false;
      if (risks.length && !confirmProduction(`${profile.label} / ${profile.database}`, risks)) return false;
      dangerConfirmed = risks.length > 0;
      return true;
    });
  }

  async function prepareExplain(requested: ConsoleTab, mode: ExplainMode) {
    try {
      const engine = engineOf(profiles.find(item => item.id === requested.connectionId));
      const span = await ipc.resolveStatement(requested.text, requested.selection, engine, sessions.current.get(requested.id));
      const current = currentTab(requested.id);
      if (!current || current.connectionId !== requested.connectionId || current.text !== requested.text || current.readOnly !== requested.readOnly) return;
      const sql = requested.text.slice(span.startUtf16, span.endUtf16);
      if (mode === 'analyze') setExplainPrompt({ tab: requested, sql });
      else explain(requested, sql, mode);
    } catch (error) { notify(errorMessage(error)); }
  }

  function finishExplainPrompt(confirmed: boolean) {
    setExplainPrompt(undefined);
    if (!confirmed || !explainPrompt) return;
    const current = currentTab(explainPrompt.tab.id);
    if (current && current.connectionId === explainPrompt.tab.connectionId && !current.readOnly && !current.preview) {
      explain(current, explainPrompt.sql, 'analyze', true);
    }
  }

  function cancel(id: string) {
    if (sessionTools.current.get(id)?.opening) {
      endTool(id);
      if (pendingParameters.current?.tabId === id) finishParameters(null);
      return;
    }
    const session = sessions.current.get(id);
    if (session && isExplaining(id)) {
      void ipc.cancelExplain(session).catch(error => notify(errorMessage(error)));
      return;
    }
    const context = runs.current.get(id);
    if (!context || context.cancelled) return;
    context.cancelled = true;
    if (pendingParameters.current?.tabId === id) finishParameters(null);
    changeTab(id, item => ({ ...item, result: { ...item.result, status: 'cancelling' } }));
    if (context.started) void ipc.cancelQuery(context.id).catch(error => notify(errorMessage(error)));
  }

  async function stopAll() {
    if (pendingParameters.current && !runs.current.has(pendingParameters.current.tabId)) finishParameters(null);
    const deadline = Date.now() + 2000;
    for (const id of explaining.current) cancel(id);
    while ((runs.current.size || explaining.current.size) && Date.now() < deadline) {
      for (const id of runs.current.keys()) cancel(id);
      await new Promise(resolve => window.setTimeout(resolve, 20));
    }
  }

  return { acknowledge, hasSession, isQuerying, isToolRunning, isToolStoppable, isBusy, holdsWork, liveStatuses, run, cancel, stopAll, transaction, prepareExplain, explainPrompt, finishExplainPrompt, close, forgetSession, parameterPrompt, finishParameters, forgetParameters };
}
