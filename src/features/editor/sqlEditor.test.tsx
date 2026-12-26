import { expect, it, vi } from 'vitest';
import { ActionRegistry } from '../../app/actions';
import { exportSqlText, importSqlText } from './sqlText';

it('run_shortcut_ignores_ime_composition', () => {
  const run = vi.fn();
  const registry = new ActionRegistry();
  registry.register({ id: 'run', labelKey: 'run', shortcut: 'Ctrl+Enter', isEnabled: () => true, run });
  expect(registry.handleShortcut(new KeyboardEvent('keydown', { key: 'Enter', ctrlKey: true, isComposing: true }))).toBe(false);
  expect(run).not.toHaveBeenCalled();
  expect(registry.handleShortcut(new KeyboardEvent('keydown', { key: 'Enter', ctrlKey: true }))).toBe(true);
  expect(run).toHaveBeenCalledOnce();
});

it('uses_one_offset_space_for_mixed_line_ending_sql_files', () => {
  const file = importSqlText('select 1;\r\nselect 2;\nselect 3;');
  expect(file.text.slice(10, 19)).toBe('select 2;');
  expect(exportSqlText(file.text, file.eol)).toBe('select 1;\r\nselect 2;\r\nselect 3;');
});
