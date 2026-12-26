import type { StringKey } from './strings';

export interface Action {
  id: string;
  labelKey: StringKey;
  label?: string;
  keywords?: string;
  shortcut?: string;
  defaultShortcut?: string;
  isEnabled: () => boolean;
  disabledReason?: () => string;
  run: () => void;
}

export class ActionRegistry {
  private readonly actions = new Map<string, Action>();
  constructor(private readonly overrides: Record<string, string> = {}) {}

  register(action: Action) { this.actions.set(action.id, { ...action, defaultShortcut: action.shortcut, shortcut: this.overrides[action.id] ?? action.shortcut }); }
  list() { return [...this.actions.values()]; }

  handleShortcut(event: KeyboardEvent) {
    if (event.isComposing || event.keyCode === 229 || event.repeat) return false;
    const shortcut = keyboardShortcut(event);
    const action = this.list().find(item => item.shortcut === shortcut && item.isEnabled());
    if (!action) return false;
    action.run();
    return true;
  }
}

export function keyboardShortcut(event: KeyboardEvent) {
  return [event.ctrlKey && 'Ctrl', event.shiftKey && 'Shift', event.altKey && 'Alt',
    event.metaKey && 'Meta', event.key === ' ' ? 'Space' : event.key.length === 1 ? event.key.toUpperCase() : event.key]
    .filter(Boolean).join('+');
}
