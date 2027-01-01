import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import * as ipc from '../../ipc/client';
import { expect, test, vi } from 'vitest';
import { LocaleContext } from '../../app/strings';
import { ExplainConfirmation, ExplainPanel } from './ExplainPanel';

const source = { connectionId: 'alpha', connectionLabel: 'First', engine: 'mysql' as const, sql: 'SELECT 1' };
const plan = { analyzed: false, sessionStatus: 'idle' as const, root: { nodeType: 'Scan', totalCost: 7, children: [] } };
const summary = { id: 1, connectionLabel: 'First', sql: 'SELECT 2', createdAt: 100 };
const saved = { ...summary, plan: { analyzed: true, root: { nodeType: 'Index', actualRows: 3, children: [] } } };

test('saves captured SQL without session status and keeps the plan visible on a limit error', async () => {
  vi.spyOn(ipc, 'listPlans').mockResolvedValue([]);
  const save = vi.spyOn(ipc, 'savePlan').mockRejectedValue({ code: 'plan_limit', message: 'Delete a saved plan first.' });
  render(<ExplainPanel plan={plan} source={source} />);
  fireEvent.click(screen.getByRole('button', { name: 'Save plan' }));
  expect((await screen.findByRole('alert')).textContent).toContain('Delete a saved plan first.');
  expect(save).toHaveBeenCalledWith({ ...source, plan: { analyzed: false, root: plan.root } });
  expect(screen.getByText('Scan')).toBeTruthy();
});

test('compares metrics, SQL and nodes then deletes the selection', async () => {
  vi.spyOn(ipc, 'listPlans').mockResolvedValue([summary]);
  vi.spyOn(ipc, 'loadPlan').mockResolvedValue(saved);
  const remove = vi.spyOn(ipc, 'deletePlan').mockResolvedValue(undefined);
  render(<ExplainPanel plan={plan} source={source} />);
  await screen.findByRole('option', { name: /First.*SELECT 2/ });
  fireEvent.change(screen.getByLabelText('Compare with'), { target: { value: '1' } });
  expect(await screen.findByText('One plan is estimated and the other is measured.')).toBeTruthy();
  expect(screen.getByText('Total cost')).toBeTruthy();
  expect(screen.getByText('SELECT 1')).toBeTruthy();
  expect(screen.getByText('SELECT 2')).toBeTruthy();
  expect(screen.getByText('Index')).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: 'Delete' }));
  await waitFor(() => expect(screen.queryByRole('option', { name: /SELECT 2/ })).toBeNull());
  expect(remove).toHaveBeenCalledWith(1);
  expect(screen.getByText('Scan')).toBeTruthy();
});

test('keeps totals when there are too many nodes', async () => {
  vi.spyOn(ipc, 'listPlans').mockResolvedValue([summary]);
  vi.spyOn(ipc, 'loadPlan').mockResolvedValue({ ...saved, plan: { ...saved.plan, root: { ...saved.plan.root, children: Array(1000).fill(plan.root) } } });
  render(<ExplainPanel plan={plan} source={source} />);
  await screen.findByRole('option', { name: /SELECT 2/ });
  fireEvent.change(screen.getByLabelText('Compare with'), { target: { value: '1' } });
  expect(await screen.findByText('These plans are too large to compare node by node.')).toBeTruthy();
  expect(screen.getByText('Total cost')).toBeTruthy();
});

test('ignores stale saved plans after changing the connection', async () => {
  let finish!: (plans: typeof summary[]) => void;
  vi.spyOn(ipc, 'listPlans').mockReturnValueOnce(new Promise(resolve => { finish = resolve; })).mockResolvedValue([]);
  const view = render(<ExplainPanel plan={plan} source={source} />);
  view.rerender(<ExplainPanel plan={plan} source={{ ...source, connectionId: 'beta' }} />);
  await act(async () => finish([summary]));
  expect(ipc.listPlans).toHaveBeenLastCalledWith('beta', 'mysql');
  expect(screen.queryByRole('option', { name: /SELECT 2/ })).toBeNull();
});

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

test('shows plan figures in Vietnamese', () => {
  render(<LocaleContext.Provider value="vi-VN"><ExplainPanel plan={{ analyzed: true, sessionStatus: 'idle', planningTime: 1, executionTime: 2.4, root: { nodeType: 'Seq Scan', planRows: 40, actualRows: 39, startupCost: 1, totalCost: 7, children: [] } }} /></LocaleContext.Provider>);
  for (const text of ['ước tính 40 · thực tế 39', 'Chi phí 1–7', 'Lập kế hoạch 1 ms', 'Thực thi 2.4 ms']) expect(screen.getByText(text)).toBeTruthy();
});
