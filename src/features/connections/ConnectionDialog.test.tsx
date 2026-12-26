import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { ConnectionDialog } from './ConnectionDialog';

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
