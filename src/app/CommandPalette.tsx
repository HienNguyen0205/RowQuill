import { Braces, Clock3, FileCode2, Play, Search, Settings, Terminal, Wrench } from 'lucide-react';
import { useId, useLayoutEffect, useRef, useState, type Ref } from 'react';
import { actionGroups, shortcutLabel, type Action, type ActionGroup } from './actions';
import { useMessage, useStrings } from './strings';

const groupLabels = {
  query: ['Query', Play],
  workspace: ['Workspace', FileCode2],
  sql: ['SQL editing', Terminal],
  tools: ['Tools', Wrench],
  settings: ['Settings', Settings],
  snippets: ['Snippets', Braces],
  history: ['History', Clock3],
} as const;

export function CommandPalette({ query, setQuery, actions, close, dialog }: {
  query: string; setQuery: (query: string) => void; actions: Action[]; close: () => void; dialog: Ref<HTMLDialogElement>;
}) {
  const strings = useStrings();
  const t = useMessage();
  const id = useId();
  const [searchFocused, setSearchFocused] = useState(false);
  const target = useRef<HTMLButtonElement>(null);
  const groups = new Map<ActionGroup, Action[]>();
  for (const action of actions) {
    const group = action.group ?? 'workspace';
    const items = groups.get(group) ?? [];
    items.push(action);
    groups.set(group, items);
  }
  const next = actionGroups.flatMap(group => groups.get(group) ?? []).find(action => action.isEnabled());
  const nextId = searchFocused && next ? `${id}-${next.id}` : undefined;
  useLayoutEffect(() => {
    if (nextId) target.current?.scrollIntoView?.({ block: 'nearest' });
  }, [nextId, query]);

  function run(action: Action) {
    close();
    action.run();
  }

  return <div className="modal-backdrop" onClick={close}>
    <dialog className="palette" aria-modal="true" aria-label={strings.palette} open ref={dialog} onClick={event => event.stopPropagation()}>
      <div className="palette-search"><Search size={17} /><input aria-label={strings.search} aria-describedby={nextId}
        placeholder={strings.search} value={query} onChange={event => setQuery(event.target.value)}
        onFocus={() => setSearchFocused(true)} onBlur={() => setSearchFocused(false)} onKeyDown={event => {
          if (event.key === 'Enter' && !event.nativeEvent.isComposing && event.keyCode !== 229 && next) {
            event.preventDefault();
            run(next);
          }
        }} /><kbd>Esc</kbd></div>
      <div className="sr-only" aria-live="polite">{nextId && next && t('Enter runs {command}').replace('{command}', next.label ?? strings[next.labelKey])}</div>
      <div className="palette-list">
        {actions.length === 0 && <p>{strings.noCommands}</p>}
        {actionGroups.map(group => {
          const items = groups.get(group);
          if (!items) return null;
          const [label, Icon] = groupLabels[group];
          return <div className="palette-group" role="group" aria-label={t(label)} key={group}>
            <h3><Icon size={14} aria-hidden="true" />{t(label)}</h3>
            {items.map(action => <button className={action === next ? 'palette-action palette-next' : 'palette-action'}
              type="button" key={action.id} id={`${id}-${action.id}`} ref={action === next ? target : undefined}
              disabled={!action.isEnabled()} onClick={() => run(action)}>
              <span>{action.label ?? strings[action.labelKey]}{!action.isEnabled() && action.disabledReason && <small>{action.disabledReason()}</small>}</span>
              <span className="palette-keys">
                {action.shortcut && <kbd>{shortcutLabel(action.shortcut)}</kbd>}
                {action === next && <kbd className="palette-enter" aria-hidden="true">↵</kbd>}
              </span>
            </button>)}
          </div>;
        })}
      </div>
    </dialog>
  </div>;
}
