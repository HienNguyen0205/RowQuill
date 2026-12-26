import { ChevronDown } from 'lucide-react';
import type { SessionStatus, TransactionAction } from '../../ipc/contracts';
import { useMessage } from '../../app/strings';

export const sessionLabels: Record<SessionStatus, string> = {
  idle: 'Auto-commit', inTransaction: 'In transaction', failedTransaction: 'Rollback required', unknown: 'State unknown', disconnected: 'Disconnected',
};

export function TransactionControls({ status, hasSession, disabled, onAction }: {
  status: SessionStatus; hasSession: boolean; disabled: boolean; onAction: (action: TransactionAction) => void;
}) {
  const t = useMessage();
  return <details className="sql-tools-menu"><summary title={t('Transaction controls')}>{t(sessionLabels[status])}<ChevronDown size={13} /></summary>
    <div className="sql-tools-popover" role="group" aria-label={t('Transaction controls')}>
      <button disabled={disabled || !['idle', 'disconnected'].includes(status)} onClick={() => onAction('begin')}>{t('Begin transaction')}</button>
      <button disabled={disabled || !hasSession || !['inTransaction', 'unknown'].includes(status)} onClick={() => onAction('commit')}>{t('Commit')}</button>
      <button disabled={disabled || !hasSession || !['inTransaction', 'failedTransaction', 'unknown'].includes(status)} onClick={() => onAction('rollback')}>{t('Rollback')}</button>
    </div>
  </details>;
}
