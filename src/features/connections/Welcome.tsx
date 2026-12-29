import { Database } from 'lucide-react';
import { useMessage } from '../../app/strings';
import type { Engine } from '../../ipc/contracts';
import { engineNames } from './connections';

const engines: Engine[] = ['postgres', 'mysql', 'sqlite'];

export function Welcome({ onPick }: { onPick: (engine: Engine) => void }) {
  const t = useMessage();
  return <div className="results-empty">
    <span className="section-icon"><Database size={22} aria-hidden="true" /></span>
    <strong>{t('Connect your first database')}</strong>
    <span>{t('Choose an engine to start.')}</span>
    <div className="welcome-engines">
      {engines.map(engine => <button type="button" className="quiet-button" key={engine}
        onClick={() => onPick(engine)}>{engineNames[engine]}</button>)}
    </div>
  </div>;
}
