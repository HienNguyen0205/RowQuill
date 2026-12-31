import { fireEvent, render, screen } from '@testing-library/react';
import { expect, test, vi } from 'vitest';
import { ExplainConfirmation, ExplainPanel } from './ExplainPanel';

test('EXPLAIN ANALYZE requires an explicit choice before executing SQL', () => {
  const approve = vi.fn();
  render(<ExplainConfirmation sql="DELETE FROM orders" onCancel={() => {}} onConfirm={approve} />);
  expect(screen.getByText('DELETE FROM orders')).toBeTruthy();
  expect(screen.getByText(/The database will run the statement\./)).toBeTruthy();
  expect(screen.queryByText(/PostgreSQL/)).toBeNull();
  expect(approve).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole('button', { name: 'Execute with ANALYZE' }));
  expect(approve).toHaveBeenCalledTimes(1);
});

test('shows plan estimates and actual row counts', () => {
  render(<ExplainPanel plan={{ analyzed: true, sessionStatus: 'idle', executionTime: 2.4, root: { nodeType: 'Seq Scan', relationName: 'orders', planRows: 40, actualRows: 39, children: [] } }} />);
  expect(screen.getByText('40 estimated · 39 actual')).toBeTruthy();
  expect(screen.getByText('2.4 ms execution')).toBeTruthy();
});
