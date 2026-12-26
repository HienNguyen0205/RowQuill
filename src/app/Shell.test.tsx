import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it } from 'vitest';
import { ActionRegistry } from './actions';
import { WorkspaceShell } from './Shell';

it('renders_workspace_and_cycles_focus', () => {
  render(<WorkspaceShell activeTabId="one" actions={new ActionRegistry()} explorer={<p>Sources</p>} editor={<p>SQL</p>} results={<p>Rows</p>} />);
  const editor = screen.getByRole('region', { name: 'SQL editor' });
  const results = screen.getByRole('region', { name: 'Query results' });
  const explorer = screen.getByRole('region', { name: 'Connections' });
  explorer.focus();
  fireEvent.keyDown(explorer, { key: 'F6' });
  expect(document.activeElement).toBe(editor);
  fireEvent.keyDown(editor, { key: 'F6' });
  expect(document.activeElement).toBe(results);
  fireEvent.keyDown(results, { key: 'F6' });
  expect(document.activeElement).toBe(explorer);
  fireEvent.keyDown(explorer, { key: 'p', ctrlKey: true, shiftKey: true });
  const palette = screen.getByRole('dialog', { name: 'Command palette' });
  fireEvent.keyDown(palette, { key: 'Escape' });
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(document.activeElement).toBe(explorer);
});

it('keeps keyboard focus inside the command palette', () => {
  const actions = new ActionRegistry();
  actions.register({ id: 'console', labelKey: 'newConsole', isEnabled: () => true, run: () => undefined });
  render(<WorkspaceShell activeTabId="one" actions={actions} explorer={null} editor={null} results={null} />);
  fireEvent.click(screen.getByRole('button', { name: /Search commands/ }));
  const search = screen.getByRole('textbox', { name: 'Search commands' });
  fireEvent.keyDown(search, { key: 'ArrowDown' });
  const command = screen.getByRole('button', { name: 'New console' });
  expect(document.activeElement).toBe(command);
  fireEvent.keyDown(command, { key: 'Tab' });
  expect(document.activeElement).toBe(search);
});
