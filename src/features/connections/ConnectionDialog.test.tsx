import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { ConnectionDialog } from './ConnectionDialog';
import { connectionRequiresReconnect, newConnection } from './connections';
import { localizeMessage } from '../../app/strings';

it.each(['postgres', 'mysql', 'sqlite'] as const)('saves the read-only grid preference for %s', engine => {
  const profile = engine === 'sqlite' ? { ...newConnection(engine), sqlitePath: 'C:/fixtures/orders.sqlite' }
    : { ...newConnection(engine), database: 'orders', user: 'tester' };
  const save = vi.fn().mockResolvedValue(undefined);
  render(<ConnectionDialog profile={profile} onClose={vi.fn()} onSave={save} onTest={vi.fn()} onOpenCa={vi.fn()} />);
  const toggle = screen.getByRole('checkbox', { name: 'Open table data read-only' }) as HTMLInputElement;
  expect(toggle.checked).toBe(false);
  fireEvent.click(toggle);
  fireEvent.click(screen.getByRole('button', { name: 'Save connection' }));
  expect(save.mock.calls[0]![0].gridReadOnly).toBe(true);
});

it('shows_connection_pending_and_a_retryable_error', async () => {
  let reject!: (error: unknown) => void;
  const test = vi.fn(() => new Promise<never>((_, rejectRequest) => { reject = rejectRequest; }));
  render(<ConnectionDialog profile={null} onClose={vi.fn()} onSave={vi.fn()} onTest={test} onOpenCa={vi.fn()} />);
  fireEvent.click(screen.getByRole('button', { name: 'Test connection' }));
  expect((screen.getByRole('button', { name: 'Testing connection…' }) as HTMLButtonElement).disabled).toBe(true);
  reject({ message: 'The server rejected the password.' });
  expect((await screen.findByRole('alert')).textContent).toContain('The server rejected the password.');
  expect((screen.getByRole('button', { name: 'Test connection' }) as HTMLButtonElement).disabled).toBe(false);
});

it('clears a private-key passphrase when SSH is disabled and re-enabled with password authentication', () => {
  const profile = { ...newConnection(), ssh: { host: 'gateway.example', port: 22, user: 'tester', knownHosts: 'known_hosts', auth: { method: 'privateKey', path: 'key' } } } as const;
  const test = vi.fn().mockResolvedValue({ database: 'postgres', serverVersion: '16' });
  render(<ConnectionDialog profile={profile} onClose={vi.fn()} onSave={vi.fn()} onTest={test} onOpenCa={vi.fn()} onChooseSsh={vi.fn()} />);
  fireEvent.change(screen.getByLabelText('Private key passphrase'), { target: { value: 'fixture-passphrase' } });
  fireEvent.click(screen.getByLabelText('Use an SSH tunnel'));
  fireEvent.click(screen.getByLabelText('Use an SSH tunnel'));
  expect((screen.getByLabelText('SSH password') as HTMLInputElement).value).toBe('');
});

it('saves a per-connection query timeout and refuses values outside the range', () => {
  const profile = newConnection();
  const save = vi.fn().mockResolvedValue(undefined);
  render(<ConnectionDialog profile={profile} onClose={vi.fn()} onSave={save} onTest={vi.fn()} onOpenCa={vi.fn()} />);
  const input = screen.getByLabelText('Query timeout (seconds)') as HTMLInputElement;
  expect(input.value).toBe('120');
  for (const value of ['', '9', '10.5', '86401']) {
    fireEvent.change(input, { target: { value } });
    fireEvent.click(screen.getByRole('button', { name: 'Save connection' }));
    expect(screen.getByRole('alert').textContent).toContain('between 10 and 86,400');
  }
  expect(save).not.toHaveBeenCalled();
  fireEvent.change(input, { target: { value: '600' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save connection' }));
  expect(save.mock.calls[0]![0].queryTimeoutSeconds).toBe(600);
});

it('asks for a reconnect when the query timeout changes, treating a missing value as 120', () => {
  const saved = { ...newConnection(), queryTimeoutSeconds: undefined };
  expect(connectionRequiresReconnect(saved, { ...saved, queryTimeoutSeconds: 120 })).toBe(false);
  expect(connectionRequiresReconnect(saved, { ...saved, queryTimeoutSeconds: 600 })).toBe(true);
});

it('translates the time limit message with its number', () => {
  expect(localizeMessage('The query exceeded its 600-second time limit.', 'vi-VN', 'timeout')).toBe('Truy vấn đã vượt giới hạn 600 giây.');
});
