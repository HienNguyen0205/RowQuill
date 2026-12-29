import type { StringKey } from './strings';

export const actionGroups = ['query', 'workspace', 'sql', 'tools', 'settings', 'snippets', 'history'] as const;
export type ActionGroup = typeof actionGroups[number];

export interface Action {
  group?: ActionGroup;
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

  register(action: Action) {
    const shortcut = action.shortcut?.startsWith('Mod+')
      ? primaryShortcut(action.shortcut.slice(4))
      : action.shortcut;
    this.actions.set(action.id, { ...action, defaultShortcut: shortcut, shortcut: this.overrides[action.id] ?? shortcut });
  }
  list() { return [...this.actions.values()]; }
  shortcutFor(id: string) { return this.actions.get(id)?.shortcut; }

  handleShortcut(event: KeyboardEvent) {
    if (ignoreShortcut(event)) return false;
    const shortcut = keyboardShortcut(event);
    const action = this.list().find(item => item.shortcut === shortcut && item.isEnabled());
    if (!action) return false;
    action.run();
    return true;
  }
}

export function isMac() { return navigator.platform.startsWith('Mac'); }

export function ignoreShortcut(event: KeyboardEvent) {
  return event.isComposing || event.keyCode === 229 || event.repeat || event.getModifierState('AltGraph');
}

export function primaryShortcut(chord: string) {
  if (!isMac()) return `Ctrl+${chord}`;
  const keys = chord.split('+');
  keys.splice(-1, 0, 'Meta');
  return keys.join('+');
}

export const paletteShortcut = () => primaryShortcut('Shift+P');
export const debuggerShortcut = () => primaryShortcut(isMac() ? 'Shift+D' : 'Alt+D');

export function shortcutLabel(shortcut?: string) {
  if (!shortcut || !isMac()) return shortcut ?? '';
  const keys = shortcut.split('+');
  const command = keys.includes('Meta') ? ['Cmd'] : [];
  return [...command, ...keys.filter(key => key !== 'Meta').map(key => key === 'Alt' ? 'Option' : key)].join('+');
}

export function keyboardShortcut(event: KeyboardEvent) {
  // Option can produce a different character for the same letter on macOS.
  const key = isMac() && event.altKey && /^[^a-z]$/i.test(event.key) && /^Key[A-Z]$/.test(event.code)
    ? event.code.slice(3) : event.key;
  return [event.ctrlKey && 'Ctrl', event.shiftKey && 'Shift', event.altKey && 'Alt',
    event.metaKey && 'Meta', key === ' ' ? 'Space' : key.length === 1 ? key.toUpperCase() : key]
    .filter(Boolean).join('+');
}
