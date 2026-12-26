import { Copy, X } from 'lucide-react';

export function CellInspector({ value, title, row, close, copy }: { value: string | null; title: string; row: number; close: () => void; copy: () => void }) {
  return <aside className="cell-inspector" aria-label="Cell inspector" data-focus-inspector tabIndex={-1}>
    <header><div><strong>{title || '(Unnamed column)'}</strong><small>Row {row.toLocaleString()}</small></div><button className="icon-button" aria-label="Copy cell value" onClick={copy}><Copy size={15} /></button><button className="icon-button" aria-label="Close inspector" onClick={close}><X size={16} /></button></header>
    <pre tabIndex={0} className={value == null || value === '' ? 'null-cell' : undefined}>{value == null ? 'NULL' : value === '' ? '(Empty string)' : value}</pre>
  </aside>;
}
