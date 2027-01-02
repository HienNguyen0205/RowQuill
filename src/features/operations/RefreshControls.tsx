import { useState } from 'react';
import { Menu } from '../../app/Menu';
import { useMessage } from '../../app/strings';
import { errorMessage } from '../../ipc/contracts';
import * as ipc from '../../ipc/client';
import { nextRefresh, readRefresh, useRefreshLoop, type RefreshPermission, type RefreshResult, type RefreshSource, type RefreshState } from './refresh';
import './refresh.css';

interface ControlProps {
  enabled: boolean;
  production: boolean;
  state: RefreshState;
  hasResult?: boolean;
  runLabel?: string;
  showError?: boolean;
  onStart(seconds: number): void;
  onRun(): void;
  onPause(): void;
  onStop(): void;
}

export function RefreshControls({ enabled, production, state, hasResult, runLabel = 'Refresh now', showError = true, onStart, onRun, onPause, onStop }: ControlProps) {
  const t = useMessage();
  const min = production ? 30 : 5;
  const [seconds, setSeconds] = useState(String(min));
  const [custom, setCustom] = useState(false);
  const interval = custom ? Number(seconds) : Math.max(min, Number(seconds));
  const valid = Number.isInteger(interval) && interval >= min && interval <= 3600;
  const running = state.phase === 'running';
  const scheduled = (running || state.phase === 'waiting') && state.intervalMs !== undefined;
  const next = nextRefresh(state, Date.now());
  return <div className="refresh-controls" role="group" aria-label={t('Auto refresh')}>
    <label>{t('Auto refresh')}
      <select aria-label={t('Refresh interval')} disabled={scheduled} value={custom ? 'custom' : String(interval)}
        onChange={event => {
          setCustom(event.target.value === 'custom');
          setSeconds(event.target.value === 'custom' ? String(min) : event.target.value);
        }}>
        {!production && <option value="5">{t('5 seconds')}</option>}
        <option value="30">{t('30 seconds')}</option>
        <option value="custom">{t('Custom interval')}</option>
      </select>
    </label>
    {custom && <label>{t('Seconds')} <input aria-label={t('Refresh interval in seconds')} type="number" min={min} max={3600} step={1}
      value={seconds} onChange={event => setSeconds(event.target.value)} disabled={scheduled} /></label>}
    <button className="quiet-button" disabled={!enabled || !valid || running || scheduled} onClick={() => onStart(interval)}>
      {t(state.phase === 'paused' ? 'Resume refresh' : 'Start refresh')}
    </button>
    <button className="quiet-button" disabled={!enabled || running} onClick={onRun}>{t(runLabel)}</button>
    {scheduled && <button className="quiet-button" onClick={onPause}>{t('Pause refresh')}</button>}
    {(scheduled || running || state.phase === 'paused') && <button className="quiet-button" onClick={onStop}>{t('Stop refresh')}</button>}
    <span className="refresh-timing" role="status">
      {running && t('Refreshing…')}
      {state.phase === 'paused' && t('Refresh paused')}
      {state.succeededAt !== undefined && <span>{t('Last refresh {time}').replace('{time}', new Date(state.succeededAt).toLocaleTimeString())}</span>}
      {next !== null && <span>{t('Next refresh {time}').replace('{time}', new Date(next).toLocaleTimeString())}</span>}
    </span>
    {showError && <RefreshError state={state} hasResult={hasResult} />}
  </div>;
}

function RefreshError({ state, hasResult }: Pick<ControlProps, 'state' | 'hasResult'>) {
  const t = useMessage();
  if (!state.error) return null;
  return <span className="notice-warning refresh-error" role="alert">{errorMessage(state.error)} {hasResult && t('Showing the last successful result.')}</span>;
}

export function ConsoleRefresh({ scope, enabled, production, hasResult, resolve, publish }: {
  scope: string;
  enabled: boolean;
  production: boolean;
  hasResult: boolean;
  resolve(): Promise<RefreshSource>;
  publish(source: RefreshSource, runId: string, result: RefreshResult): boolean;
}) {
  const t = useMessage();
  const { loop, state } = useRefreshLoop(scope, enabled);
  const next = nextRefresh(state, Date.now());
  function start(seconds?: number) {
    let source: RefreshSource | undefined;
    let permission: RefreshPermission | undefined;
    loop.start(async signal => {
      source ??= await resolve();
      if (signal.aborted) return;
      permission ??= await ipc.prepareRefresh(source, seconds);
      if (signal.aborted) return;
      const { runId, result } = await readRefresh(source, permission, signal, seconds);
      if (source.kind === 'console' && !publish(source, runId, result)) {
        await ipc.releaseResult(`refresh:${source.tabId}`).catch(() => {});
        loop.stop();
      }
    }, seconds);
  }
  return <>
    <Menu className="refresh-menu" title={t('Auto refresh')} label={state.phase === 'running' ? t('Refreshing…') : state.phase === 'paused' ? t('Refresh paused')
      : next !== null ? t('Next refresh {time}').replace('{time}', new Date(next).toLocaleTimeString()) : t('Auto refresh')}>
      <RefreshControls enabled={enabled} production={production} state={state} showError={false}
        onStart={start} onRun={() => { if (state.phase === 'waiting') loop.runNow(); else start(); }}
        onPause={() => loop.stop('paused')} onStop={() => loop.stop()} />
    </Menu>
    <RefreshError state={state} hasResult={hasResult} />
  </>;
}
