import { expect, test, vi } from 'vitest';
import { ActionRegistry } from './actions';
import { pushClosed } from './closedTabs';
import type { WorkspaceDraft } from '../ipc/contracts';

function draft(id: string, text = 'SELECT 1'): WorkspaceDraft {
  return {
    id, title: id, text, savedText: text, eol: '\r\n', path: 'C:/queries/test.sql', readOnly: true,
    connectionId: 'local', selection: { anchorUtf16: 1, focusUtf16: 4 },
  };
}

test('e08_push_closed retains ten SQL drafts in close order and strips runtime state', () => {
  const first = { ...draft('one'), result: { status: 'running' }, generatedBindings: { secret: 'value' } };
  const second = { ...draft('two'), savedText: 'SELECT 2' };
  const older = pushClosed([], first);
  const stack = pushClosed(older, second);
  second.selection.anchorUtf16 = 0;
  expect(stack.map(item => item.id)).toEqual(['two', 'one']);
  expect(stack[0]).toMatchObject({
    savedText: 'SELECT 2', text: 'SELECT 1', eol: '\r\n', path: 'C:/queries/test.sql',
    readOnly: true, selection: { anchorUtf16: 1, focusUtf16: 4 },
  });
  expect(stack[1]).not.toHaveProperty('result');
  expect(stack[1]).not.toHaveProperty('generatedBindings');
  expect(pushClosed(stack, { ...draft('preview'), preview: true })).toBe(stack);
  const full = Array.from({ length: 9 }, (_, index) => draft(String(index))).reduce(pushClosed, stack);
  expect(full.map(item => item.id)).toEqual(['8', '7', '6', '5', '4', '3', '2', '1', '0', 'two']);
});

test('e08_push_closed counts UTF-8 and evicts older drafts before newer ones', () => {
  const first = draft('one', 'a'.repeat(2 * 1024 * 1024));
  const second = draft('two', '🦉'.repeat(1024 * 1024));
  expect(pushClosed([first], second)).toEqual([expect.objectContaining({ id: 'two' })]);
  expect(pushClosed([first], { ...second, savedText: first.text })).toEqual([first]);
});

test('e08_push_closed shortcut ignores composition and disabled actions', () => {
  const reopen = vi.fn();
  const actions = new ActionRegistry();
  actions.register({ id: 'reopen-closed', labelKey: 'reopenClosed', shortcut: 'Ctrl+Shift+T', isEnabled: () => true, run: reopen });
  const chord = { key: 'T', ctrlKey: true, shiftKey: true };
  expect(actions.handleShortcut(new KeyboardEvent('keydown', { ...chord, isComposing: true }))).toBe(false);
  expect(reopen).not.toHaveBeenCalled();
  expect(actions.handleShortcut(new KeyboardEvent('keydown', chord))).toBe(true);
  expect(reopen).toHaveBeenCalledOnce();
  actions.register({ id: 'reopen-closed', labelKey: 'reopenClosed', shortcut: 'Ctrl+Shift+T', isEnabled: () => false, run: reopen });
  expect(actions.handleShortcut(new KeyboardEvent('keydown', chord))).toBe(false);
  expect(reopen).toHaveBeenCalledOnce();
});
