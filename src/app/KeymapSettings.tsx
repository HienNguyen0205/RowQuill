import { useState } from 'react';
import { TableDialog } from '../features/table/EditDiff';
import { debuggerShortcut, ignoreShortcut, isMac, keyboardShortcut, paletteShortcut, primaryShortcut, shortcutLabel, type Action } from './actions';
import { useMessage, useStrings } from './strings';

export function shortcutConflict(id: string, shortcut: string, actions: Pick<Action, 'id' | 'shortcut'>[], overrides: Record<string, string>) {
  if (['F2', 'F6', 'Shift+F6', paletteShortcut(), debuggerShortcut(), 'Ctrl+Space', 'Tab', 'Escape'].includes(shortcut)) return 'workspace navigation';
  if (isMac() && ['H', 'M', 'Q', 'W', 'Space', 'Alt+H', 'Alt+W'].some(key => primaryShortcut(key) === shortcut)) return 'macOS';
  if (id.startsWith('template-') && (['A', 'C', 'D', 'F', 'R', 'V', 'X', 'Z', 'Shift+Z', '.', 'I'].some(key => primaryShortcut(key) === shortcut) ||
      ['F4', 'F5', 'F9', 'F10', 'Shift+F10', 'Alt+F4', 'Alt+Tab', 'Alt+Space', 'Meta+Tab', 'Ctrl+Shift+Escape', 'Ctrl+Alt+Delete'].includes(shortcut))) {
    return 'editor or system';
  }
  return actions.find(action => action.id !== id && (overrides[action.id] ?? action.shortcut) === shortcut)?.id;
}

export function KeymapSettings({ actions, overrides, onApply, onClose }: {
  actions: Action[]; overrides: Record<string, string>; onApply: (value: Record<string, string>) => void; onClose: () => void;
}) {
  const strings = useStrings();
  const t = useMessage();
  const [draft, setDraft] = useState(overrides);
  const [error, setError] = useState('');
  return <TableDialog title="Keyboard shortcuts" description="Focus a shortcut field and press a key combination." onClose={onClose}>
    <div className="table-dialog-content keymap-list">
      {error && <p role="alert" className="notice-error">{error}</p>}
      {actions.map(action => <label key={action.id}>{action.label ?? strings[action.labelKey]}
        <input readOnly aria-label={`${t('Shortcut for')} ${strings[action.labelKey]}`} value={shortcutLabel(draft[action.id] ?? action.shortcut)} placeholder={t('Unassigned')} onKeyDown={event => {
          if (['Control', 'Alt', 'Shift', 'Meta', 'Tab', 'Escape'].includes(event.key) || ignoreShortcut(event.nativeEvent)) return;
          const shortcut = keyboardShortcut(event.nativeEvent);
          event.preventDefault();
          if (!event.ctrlKey && !event.altKey && !event.metaKey && !/^F(?:[1-9]|1[0-2])$/.test(event.key)) { setError(t('Use a modifier key or a function key.')); return; }
          const conflict = shortcutConflict(action.id, shortcut, actions, draft);
          if (conflict) { setError(t('{shortcut} is already used by {action}.').replace('{shortcut}', shortcutLabel(shortcut)).replace('{action}', conflict)); return; }
          setError(''); setDraft(current => ({ ...current, [action.id]: shortcut }));
        }} />
      </label>)}
    </div>
    <footer className="dialog-footer"><button className="quiet-button" onClick={() => { setError(''); setDraft({}); }}>{t('Reset defaults')}</button><button className="primary-button" disabled={!!error} onClick={() => onApply(draft)}>{t('Save shortcuts')}</button></footer>
  </TableDialog>;
}
