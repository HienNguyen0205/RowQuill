import { Copy, X } from 'lucide-react';
import { useState } from 'react';
import { useMessage } from '../../app/strings';
import { JsonViewer } from './JsonViewer';

export function CellInspector({ value, masked, title, row, close, copy, copyText, edit }: { value: string | null; masked?: boolean; title: string; row: number; close: () => void; copy: () => void; copyText: (text: string) => void; edit?: () => void }) {
  const t = useMessage();
  const [tree, setTree] = useState(false);
  return <aside className="cell-inspector" aria-label={t('Cell inspector')} data-focus-inspector tabIndex={-1}>
    <header><div><strong>{title || t('(Unnamed column)')}</strong><small>{t('Row {row}').replace('{row}', row.toLocaleString())}</small></div><button className="icon-button" aria-label={t('Copy cell value')} onClick={copy}><Copy size={15} /></button><button className="icon-button" aria-label={t('Close inspector')} onClick={close}><X size={16} /></button></header>
    {!masked && value !== null && <div className="json-controls"><button type="button" className="quiet-button" aria-pressed={tree} onClick={() => setTree(!tree)}>{t(tree ? 'View raw text' : 'View JSON tree')}</button>
      {edit && <button type="button" className="quiet-button" onClick={edit}>{t('Edit JSON')}</button>}</div>}
    {!masked && tree && value !== null && <JsonViewer raw={value} copy={copyText} />}
    <pre hidden={!masked && tree && value !== null} aria-label={masked ? t('Masked value') : undefined} tabIndex={0} className={value == null || value === '' ? 'null-cell' : undefined}>{value == null ? 'NULL' : value === '' ? t('(Empty string)') : value}</pre>
  </aside>;
}
