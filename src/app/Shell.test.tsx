import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { ActionRegistry } from './actions';
import { WorkspaceShell } from './Shell';

it('palette_displays_shortcut_and_disabled_reason', () => {
  const actions = new ActionRegistry();
  actions.register({ id: 'run', labelKey: 'run', shortcut: 'Ctrl+Enter', isEnabled: () => false, disabledReason: () => 'Connect PostgreSQL first.', run: () => undefined });
  render(<WorkspaceShell activeTabId="one" actions={actions} explorer={null} editor={null} results={null} />);
  fireEvent.click(screen.getByRole('button', { name: /Search commands/ }));
  expect(screen.getByRole('dialog', { name: 'Command palette' }).textContent).toContain('Ctrl+Enter');
  expect(screen.getByText('Connect PostgreSQL first.')).toBeTruthy();
});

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

it('includes the cell inspector in focus cycling while it is open', () => {
  render(<WorkspaceShell activeTabId="one" actions={new ActionRegistry()} explorer={null} editor={null}
    results={<aside data-focus-inspector tabIndex={-1} aria-label="Cell inspector" />} />);
  const results = screen.getByRole('region', { name: 'Query results' });
  const inspector = screen.getByRole('complementary', { name: 'Cell inspector' });
  results.focus();
  fireEvent.keyDown(results, { key: 'F6' });
  expect(document.activeElement).toBe(inspector);
  fireEvent.keyDown(inspector, { key: 'F6' });
  expect(document.activeElement).toBe(screen.getByRole('region', { name: 'Connections' }));
});

it('uses macOS modifiers in the palette and dispatches an Option letter shortcut', () => {
  const platform = vi.spyOn(navigator, 'platform', 'get').mockReturnValue('MacIntel');
  try {
    const actions = new ActionRegistry();
    const run = vi.fn();
    actions.register({ id: 'format', labelKey: 'format', shortcut: 'Mod+Alt+L', isEnabled: () => true, run });
    render(<WorkspaceShell activeTabId="one" actions={actions} explorer={null} editor={null} results={null} />);
    fireEvent.keyDown(window, { key: 'P', metaKey: true, shiftKey: true });
    const palette = screen.getByRole('dialog', { name: 'Command palette' });
    expect(palette.textContent).toContain('Cmd+Option+L');
    fireEvent.keyDown(palette, { key: 'Escape' });
    fireEvent.keyDown(window, { key: '¬', code: 'KeyL', metaKey: true, altKey: true });
    expect(run).toHaveBeenCalledOnce();
  } finally {
    platform.mockRestore();
  }
});

it('shows the logo as decoration and runs the highlighted enabled command', () => {
  const actions = new ActionRegistry();
  const disabled = vi.fn();
  const settings = vi.fn();
  const explain = vi.fn();
  actions.register({ id: 'theme', labelKey: 'toggleTheme', group: 'settings', isEnabled: () => true, run: settings });
  actions.register({ id: 'run', labelKey: 'run', group: 'query', isEnabled: () => false, run: disabled });
  actions.register({ id: 'explain', labelKey: 'explain', group: 'query', isEnabled: () => true, run: explain });
  const { container } = render(<WorkspaceShell activeTabId="one" actions={actions} explorer={null} editor={null} results={null} />);
  expect(container.querySelector('.brand img')?.getAttribute('src')).toContain('svg');
  expect(container.querySelector('.brand img')?.getAttribute('alt')).toBe('');
  fireEvent.click(screen.getByRole('button', { name: /Search commands/ }));
  const search = screen.getByRole('textbox', { name: 'Search commands' });
  const next = screen.getByRole('button', { name: 'Explain statement' });
  expect(search.getAttribute('aria-describedby')).toBe(next.id);
  expect(next.querySelector('.palette-enter')?.textContent).toBe('↵');
  fireEvent.change(search, { target: { value: 'Run statement' } });
  expect(search.hasAttribute('aria-describedby')).toBe(false);
  fireEvent.keyDown(search, { key: 'Enter' });
  expect(disabled).not.toHaveBeenCalled();
  fireEvent.change(search, { target: { value: '' } });
  fireEvent.keyDown(search, { key: 'Enter' });
  expect(explain).toHaveBeenCalledOnce();
  expect(settings).not.toHaveBeenCalled();
});
