import { Bug, CircleDot, LoaderCircle, Play, RotateCw, SkipForward, Square } from 'lucide-react';
import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent } from 'react';
import { useMessage } from '../../app/strings';
import * as ipc from '../../ipc/client';
import { errorMessage, type DebuggerAction, type DebuggerEvent, type DebuggerPaused, type DebuggerRoutine, type ObjectRef } from '../../ipc/contracts';
import { TableDialog } from '../table/EditDiff';
import './debugger.css';

type Phase = 'loading' | 'idle' | 'starting' | 'running' | 'paused' | 'stopping' | 'finished' | 'stopped' | 'failed';

const statuses: Record<Phase, string> = {
  loading: 'Reading routine and debugger availability…',
  idle: 'Ready to debug',
  starting: 'Starting an isolated debug session…',
  running: 'Running the routine…',
  paused: 'Paused at line {line}',
  stopping: 'Stopping the session…',
  finished: 'Routine finished. Transaction rolled back.',
  stopped: 'Debugging stopped.',
  failed: 'Debugger session ended.',
};

export function PlpgsqlDebugger({ object, workspaceId, onClose }: {
  object: ObjectRef; workspaceId: string; onClose: () => void;
}) {
  const t = useMessage();
  const [routine, setRoutine] = useState<DebuggerRoutine>();
  const [phase, setPhase] = useState<Phase>('loading');
  const [args, setArgs] = useState<(string | null)[]>([]);
  const [breakpoints, setBreakpoints] = useState<number[]>([]);
  const [snapshot, setSnapshot] = useState<DebuggerPaused>();
  const [focusLine, setFocusLine] = useState(1);
  const [error, setError] = useState('');
  const [refresh, setRefresh] = useState(0);
  const [waiting, setWaiting] = useState(false);
  const [closing, setClosing] = useState(false);
  const run = useRef<string | undefined>(undefined);
  const isClosing = useRef(false);
  const inFlight = useRef(false);
  const source = useRef<HTMLDivElement>(null);
  const startButton = useRef<HTMLButtonElement>(null);
  const stopButton = useRef<HTMLButtonElement>(null);
  const pausedLine = snapshot?.line;
  const lines = routine?.source.replace(/\r?\n$/, '').split(/\r?\n/) ?? [];
  const working = phase === 'starting' || phase === 'running' || phase === 'stopping';
  const active = working || phase === 'paused';
  const canStart = !!routine && !active && !closing;

  useEffect(() => {
    let current = true;
    setPhase('loading'); setRoutine(undefined); setError(''); setFocusLine(1);
    setSnapshot(undefined); setBreakpoints([]);
    void ipc.preparePlpgsqlDebugger(workspaceId, object).then(preview => {
      if (!current) return;
      setRoutine(preview);
      setArgs(preview.arguments.map(() => ''));
      setPhase('idle');
    }).catch(problem => {
      if (current) { setError(errorMessage(problem)); setPhase('failed'); }
    });
    return () => { current = false; };
  }, [object, workspaceId, refresh]);

  useLayoutEffect(() => {
    const line = pausedLine == null ? undefined : source.current?.querySelector(`[data-line="${pausedLine}"]`);
    line?.scrollIntoView({ block: 'nearest' });
    const focused = document.activeElement;
    if (!source.current?.closest('dialog')?.contains(focused) || focused?.matches(':disabled')) {
      (line?.querySelector('button') ?? startButton.current ?? stopButton.current)?.focus();
    }
  }, [pausedLine, phase]);

  function pending(value: boolean) {
    inFlight.current = value;
    setWaiting(value);
  }

  function receive(id: string, event: DebuggerEvent) {
    if (run.current !== id || isClosing.current) return;
    pending(false);
    if (event.type === 'paused') {
      setSnapshot(event); setBreakpoints(event.breakpoints); setFocusLine(event.line); setPhase('paused');
    } else {
      setSnapshot(undefined);
      setPhase(event.type);
      if (event.type !== 'running') run.current = undefined;
      if (event.type === 'failed') {
        const error = event.error;
        setError(error.code === 'debug_failed' && error.details
          ? `${error.message} · ${error.details}`
          : errorMessage(error));
      }
    }
  }

  async function start() {
    if (!canStart || run.current || isClosing.current) return;
    const id = crypto.randomUUID();
    run.current = id;
    setError(''); setSnapshot(undefined); setPhase('starting');
    try { await ipc.startPlpgsqlDebugger(workspaceId, id, args, breakpoints, event => receive(id, event)); }
    catch (problem) {
      if (run.current === id) { run.current = undefined; setError(errorMessage(problem)); setPhase('failed'); }
    }
  }

  async function act(action: DebuggerAction) {
    const id = run.current;
    if (!id || inFlight.current || phase !== 'paused' || isClosing.current) return;
    pending(true);
    setError('');
    try { await ipc.actPlpgsqlDebugger(workspaceId, id, action); }
    catch (problem) {
      if (run.current === id) { pending(false); setError(errorMessage(problem)); }
    }
  }

  function toggle(line: number) {
    if (working || waiting || closing) return;
    if (breakpoints.length >= 32 && !breakpoints.includes(line)) {
      setError(t('Choose up to 32 breakpoint lines.')); return;
    }
    if (!active) setBreakpoints(current => current.includes(line) ? current.filter(value => value !== line) : [...current, line]);
    else void act({ kind: 'toggleBreakpoint', line });
  }

  async function stop() {
    const id = run.current;
    if (!id || phase === 'stopping' || isClosing.current) return;
    const previous = phase;
    setPhase('stopping'); setError('');
    try { await ipc.stopPlpgsqlDebugger(workspaceId, id); }
    catch (problem) {
      if (run.current === id) { setPhase(previous); setError(errorMessage(problem)); }
    }
  }

  async function close() {
    if (isClosing.current) return;
    isClosing.current = true;
    setClosing(true);
    setSnapshot(undefined);
    try { await ipc.closePlpgsqlDebugger(workspaceId); run.current = undefined; onClose(); }
    catch (problem) {
      isClosing.current = false;
      run.current = undefined;
      pending(false); setClosing(false); setError(errorMessage(problem)); setPhase('failed');
    }
  }

  function shortcuts(event: KeyboardEvent) {
    if (event.nativeEvent.isComposing || event.ctrlKey || event.metaKey || event.altKey || closing) return;
    if (event.key === 'F5') {
      event.preventDefault();
      if (event.shiftKey) void stop();
      else if (phase === 'paused') void act({ kind: 'continue' });
      else void start();
    } else if (event.key === 'F10' && !event.shiftKey) {
      event.preventDefault();
      void act({ kind: 'stepOver' });
    }
  }

  function sourceKey(event: KeyboardEvent<HTMLButtonElement>, line: number) {
    if (event.nativeEvent.isComposing || event.ctrlKey || event.altKey || event.metaKey || event.shiftKey) return;
    if (event.key === 'F9') { event.preventDefault(); toggle(line); return; }
    const next = event.key === 'ArrowUp' ? line - 1 : event.key === 'ArrowDown' ? line + 1
      : event.key === 'Home' ? 1 : event.key === 'End' ? lines.length : undefined;
    if (next !== undefined && next >= 1 && next <= lines.length) {
      event.preventDefault(); setFocusLine(next);
      source.current?.querySelector<HTMLButtonElement>(`[data-line="${next}"] button`)?.focus();
    }
  }

  return <TableDialog title="PL/pgSQL debugger" description={routine?.signature ?? object.name}
    icon={<Bug size={18} />} className="plpgsql-dialog" busy={closing} onClose={() => void close()} onKeyDown={shortcuts}>
    <div className="plpgsql-content">
      {routine && <section className="debug-call" aria-label={t('Routine call')}>
        <div><pre tabIndex={0} aria-label={t('SQL to run')}>{routine.callSql}</pre>
          <small>{t('The debugger opens a separate transaction and rolls it back. External or non-transactional effects can persist.')}</small></div>
        {!!routine.arguments.length && <fieldset className="debug-arguments" disabled={active || closing}>
          <legend>{t('Routine arguments')}</legend>
          {routine.arguments.map((argument, index) => {
            const label = `${argument.name} · ${argument.dataType}`;
            return <div className="debug-argument" key={index}>
              <label>{label}<input value={args[index] ?? ''} disabled={args[index] === null}
                onChange={event => setArgs(current => current.map((value, position) => position === index ? event.target.value : value))} /></label>
              <label><input aria-label={`${argument.name} NULL`} type="checkbox" checked={args[index] === null}
                onChange={event => setArgs(current => current.map((value, position) => position === index ? event.target.checked ? null : '' : value))} /> NULL</label>
            </div>;
          })}
        </fieldset>}
      </section>}
      <div className="debug-toolbar">
        <p role="status" className={phase === 'paused' ? 'debug-paused' : ''}>
          {(working || closing || phase === 'loading') && <LoaderCircle className="spin" size={15} />}
          {t(closing ? 'Closing the debugger…' : statuses[phase]).replace('{line}', String(snapshot?.line ?? ''))}
        </p>
        <div className="debug-controls" aria-label={t('Debugger commands')} role="group">
          {!active && routine && <button ref={startButton} type="button" className="primary-button" disabled={!canStart} onClick={() => void start()}><Play size={14} />{t('Start debugging')} <kbd>F5</kbd></button>}
          {active && <><button type="button" className="primary-button" disabled={phase !== 'paused' || waiting || closing} onClick={() => void act({ kind: 'continue' })}><Play size={14} />{t('Continue')} <kbd>F5</kbd></button>
            <button type="button" className="quiet-button" disabled={phase !== 'paused' || waiting || closing} onClick={() => void act({ kind: 'stepOver' })}><SkipForward size={14} />{t('Step over')} <kbd>F10</kbd></button>
            <button ref={stopButton} type="button" className="quiet-button" disabled={phase === 'stopping' || closing} onClick={() => void stop()}><Square size={14} />{t('Stop debugging')} <kbd>Shift F5</kbd></button></>}
          {!active && phase !== 'loading' && <button type="button" className="icon-button" title={t('Reload routine')} aria-label={t('Reload routine')} disabled={closing} onClick={() => setRefresh(value => value + 1)}><RotateCw size={15} /></button>}
        </div>
      </div>
      {error && <p role="alert" className="notice-error debug-error">{error}</p>}
      {routine && <div className="debug-body">
        <section className="debug-pane" aria-label={t('PL/pgSQL source')}>
          <header><strong>{t('Source')}</strong><span><kbd>↑ ↓</kbd> {t('Move')} · <kbd>F9</kbd> {t('Breakpoint')}</span></header>
          <div className="debug-source" ref={source}>
            {lines.map((text, index) => {
              const line = index + 1;
              const selected = breakpoints.includes(line);
              return <div data-line={line} className={snapshot?.line === line ? 'debug-line current' : 'debug-line'} key={line}>
                <button type="button" className={selected ? 'debug-gutter marked' : 'debug-gutter'} aria-disabled={working || waiting || closing}
                  aria-current={snapshot?.line === line ? 'true' : undefined} aria-pressed={selected}
                  aria-label={t(selected ? 'Remove breakpoint at line {line}' : 'Set breakpoint at line {line}').replace('{line}', String(line))}
                  tabIndex={line === focusLine ? 0 : -1} onFocus={() => setFocusLine(line)}
                  onKeyDown={event => sourceKey(event, line)} onClick={() => toggle(line)}>
                  {selected && <CircleDot size={12} />}{line}
                </button><code>{text || ' '}</code>
              </div>;
            })}
          </div>
        </section>
        <section className="debug-pane debug-locals" aria-label={t('Local variables')}>
          <header><strong>{t('Local variables')}</strong>{snapshot && <span>{snapshot.variables.length}{snapshot.variablesLimited ? '+' : ''}</span>}</header>
          {snapshot ? <div className="debug-variables" tabIndex={0}>
            {snapshot.variables.length ? <table><thead><tr><th>{t('Name')}</th><th>{t('Type')}</th><th>{t('Value')}</th></tr></thead>
              <tbody>{snapshot.variables.map((variable, index) => <tr key={index}>
                <th scope="row">{variable.name}</th><td>{variable.dataType}</td><td><code>{variable.value === '' ? "''" : variable.value ?? 'NULL'}{variable.truncated ? '…' : ''}</code></td>
              </tr>)}</tbody></table> : <p>{t('No local variables at this line.')}</p>}
          </div> : <p className="debug-placeholder">{t('Variables appear when the routine pauses.')}</p>}
        </section>
      </div>}
    </div>
  </TableDialog>;
}
