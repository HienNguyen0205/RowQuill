import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { ConnectionDialog } from './ConnectionDialog';
import { newConnection } from './connections';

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
