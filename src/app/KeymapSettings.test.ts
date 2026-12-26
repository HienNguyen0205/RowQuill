import { expect, test } from 'vitest';
import { shortcutConflict } from './KeymapSettings';

test('prevents reusing a shortcut owned by another command or workspace navigation', () => {
  const actions = [{ id: 'run', shortcut: 'Ctrl+Enter' }, { id: 'open', shortcut: 'Ctrl+O' }];
  expect(shortcutConflict('open', 'Ctrl+Enter', actions, {})).toBe('run');
  expect(shortcutConflict('open', 'F6', actions, {})).toBeTruthy();
  expect(shortcutConflict('open', 'Ctrl+O', actions, {})).toBeUndefined();
});
