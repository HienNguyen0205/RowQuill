import { Copy, X } from 'lucide-react';
import { useMessage } from '../../app/strings';

export function CellInspector({ value, title, row, close, copy }: { value: string | null; title: string; row: number; close: () => void; copy: () => void }) {
  const t = useMessage();
  return <aside className="cell-inspector" aria-label={t('Cell inspector')} data-focus-inspector tabIndex={-1}>
    <header><div><strong>{title || t('(Unnamed column)')}</strong><small>{t('Row {row}').replace('{row}', row.toLocaleString())}</small></div><button className="icon-button" aria-label={t('Copy cell value')} onClick={copy}><Copy size={15} /></button><button className="icon-button" aria-label={t('Close inspector')} onClick={close}><X size={16} /></button></header>
    <pre tabIndex={0} className={value == null || value === '' ? 'null-cell' : undefined}>{value == null ? 'NULL' : value === '' ? t('(Empty string)') : value}</pre>
  </aside>;
}
