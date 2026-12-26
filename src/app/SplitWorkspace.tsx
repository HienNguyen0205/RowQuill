import { PanelRightClose } from 'lucide-react';
import type { ReactNode } from 'react';

export function SplitWorkspace({ primary, companion }: { primary: ReactNode; companion?: { title: string; editor: ReactNode; activate: () => void; close: () => void } }) {
  return <div className={`split-editor${companion ? ' split-editor-open' : ''}`}>
    <div className="split-primary">{primary}</div>
    {companion && <section className="split-secondary" aria-label="Side-by-side SQL tab"><header>
      <button className="quiet-button" onClick={companion.activate}>{companion.title}</button>
      <button className="icon-button" aria-label="Close split workspace" onClick={companion.close}><PanelRightClose size={15} /></button>
    </header>{companion.editor}</section>}
  </div>;
}
