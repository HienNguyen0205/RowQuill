import type { ConsoleTab } from './workspaceModel';

export type InkState = 'idle' | 'running' | 'failed';
export function inkState({ result, status, closedByCancel }: ConsoleTab): InkState {
  if (result.status === 'running' || result.status === 'cancelling') return 'running';
  if (result.error || result.status === 'failed' || result.status === 'disconnected') return 'failed';
  if (status === 'disconnected' && !closedByCancel) return 'failed';
  return 'idle';
}

export function InkLine({ state }: { state: InkState }) {
  return <div className="ink-line" data-state={state} aria-hidden="true">
    <svg viewBox="0 0 4800 14" preserveAspectRatio="none">
      <path d={wave} />
    </svg>
  </div>;
}

const wave = 'M0 7' + ' q12 -9 24 0 t24 0'.repeat(100);
