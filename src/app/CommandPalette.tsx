import { Search } from 'lucide-react';
import type { Ref } from 'react';
import { shortcutLabel, type Action } from './actions';
import { useStrings } from './strings';

export function CommandPalette({ query, setQuery, actions, close, dialog }: { query: string; setQuery: (query: string) => void; actions: Action[]; close: () => void; dialog: Ref<HTMLDialogElement> }) {
  const strings = useStrings();
  return <div className="modal-backdrop" onClick={close}>
    <dialog className="palette" aria-modal="true" aria-label={strings.palette} open ref={dialog} onClick={event => event.stopPropagation()}>
      <div className="palette-search"><Search size={17} /><input aria-label={strings.search} placeholder={strings.search} value={query} onChange={event => setQuery(event.target.value)} onKeyDown={event => {
        if (event.key === 'Enter' && !event.nativeEvent.isComposing && event.keyCode !== 229) { const action = actions.find(item => item.isEnabled()); if (action) { close(); action.run(); } }
      }} /><kbd>Esc</kbd></div>
      <div className="palette-list">
        {actions.length === 0 && <p>{strings.noCommands}</p>}
        {actions.map(action => <button className="palette-action" type="button" key={action.id} disabled={!action.isEnabled()} onClick={() => { close(); action.run(); }}>
          <span>{action.label ?? strings[action.labelKey]}{!action.isEnabled() && action.disabledReason && <small>{action.disabledReason()}</small>}</span>
          {action.shortcut && <kbd>{shortcutLabel(action.shortcut)}</kbd>}
        </button>)}
      </div>
    </dialog>
  </div>;
}
