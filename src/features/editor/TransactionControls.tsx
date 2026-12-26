import { ChevronDown } from 'lucide-react';
import type { SessionStatus, TransactionAction } from '../../ipc/contracts';

export const sessionLabels: Record<SessionStatus, string> = {
  idle: 'Auto-commit', inTransaction: 'In transaction', failedTransaction: 'Rollback required', unknown: 'State unknown', disconnected: 'Disconnected',
};

export function TransactionControls({ status, disabled, onAction }: {
  status: SessionStatus; disabled: boolean; onAction: (action: TransactionAction) => void;
}) {
  return <details className="sql-tools-menu"><summary title="Transaction controls">{sessionLabels[status]}<ChevronDown size={13} /></summary>
    <div className="sql-tools-popover" role="group" aria-label="Transaction controls">
      <button disabled={disabled || !['idle', 'disconnected'].includes(status)} onClick={() => onAction('begin')}>Begin transaction</button>
      <button disabled={disabled || !['inTransaction', 'unknown'].includes(status)} onClick={() => onAction('commit')}>Commit</button>
      <button disabled={disabled || !['inTransaction', 'failedTransaction', 'unknown'].includes(status)} onClick={() => onAction('rollback')}>Rollback</button>
    </div>
  </details>;
}
