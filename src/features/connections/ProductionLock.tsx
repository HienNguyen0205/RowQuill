import { LockKeyhole, LockKeyholeOpen } from 'lucide-react';
import { useEffect, useState } from 'react';
import { useMessage } from '../../app/strings';
import * as ipc from '../../ipc/client';
import type { SafetyStatus } from '../../ipc/contracts';

export function lockTime(remainingMs: number) {
  const seconds = Math.ceil(remainingMs / 1000);
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`;
}

export function ProductionLock({ connectionId, onOpen }: { connectionId: string; onOpen: () => void }) {
  const t = useMessage();
  const [view, setView] = useState<{ connectionId: string; status: SafetyStatus }>();
  useEffect(() => {
    let live = true;
    async function read() {
      try {
        const status = await ipc.safetyStatus(connectionId);
        if (live) setView({ connectionId, status });
      } catch {
        if (live) setView(undefined);
      }
    }
    void read();
    const timer = window.setInterval(() => void read(), 1000);
    return () => { live = false; window.clearInterval(timer); };
  }, [connectionId]);
  const remaining = view?.connectionId === connectionId ? view.status?.remainingMs ?? 0 : 0;
  return <button type="button" className="quiet-button production-lock" onClick={onOpen}
    aria-label={t(remaining ? 'Production unlocked' : 'Production locked')}>
    {remaining ? <LockKeyholeOpen size={14} /> : <LockKeyhole size={14} />}
    {remaining ? lockTime(remaining) : t('Locked')}
  </button>;
}
