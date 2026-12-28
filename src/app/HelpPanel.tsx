import { version } from '../../package.json';
import { TableDialog } from '../features/table/EditDiff';
import { paletteShortcut, shortcutLabel, type Action } from './actions';
import { useMessage, useStrings } from './strings';

export function HelpPanel({ actions, onClose }: { actions: Action[]; onClose: () => void }) {
  const strings = useStrings();
  const t = useMessage();
  const shortcuts = ['find-object', 'run', 'run-script', 'stop', 'format'].flatMap(id => {
    const action = actions.find(item => item.id === id);
    return action?.shortcut ? [[action.shortcut, strings[action.labelKey]]] : [];
  });
  shortcuts.push(['F6', t('Switch panel')], ['F2', t('Edit the selected table cell')], [paletteShortcut(), strings.palette]);
  return <TableDialog title={strings.help} description={`Rowquill ${version}`} onClose={onClose}>
    <div className="table-dialog-content">
      <p>Windows · macOS · Ubuntu</p>
      <p>PostgreSQL 16–18 · MySQL 8.4 · SQLite 3</p>
      <p>{t('Review staged table changes before applying the transaction.')}</p>
      <dl className="help-shortcuts">{shortcuts.map(([shortcut, label]) => <div key={shortcut}><dt>{label}</dt><dd><kbd>{shortcutLabel(shortcut)}</kbd></dd></div>)}</dl>
    </div>
    <footer className="dialog-footer"><button className="quiet-button" data-autofocus onClick={onClose}>{t('Close')}</button></footer>
  </TableDialog>;
}
