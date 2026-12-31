import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import fixture from '../../../tests/fixtures/ipc/query-events.json';
import type { QueryEvent } from '../../ipc/contracts';
import { ResultsPreview } from './ResultsPreview';
import { emptyResult, updateResult } from './results';

it('shows the script outcome when a later query is cancelled after a write', () => {
  render(<ResultsPreview result={{ ...emptyResult, status: 'cancelled', sets: { 0: { ...emptyResult, affectedRows: '1' } } }} />);
  expect(screen.getByText('Query cancelled')).toBeTruthy();
  expect(screen.queryByText('Statement completed')).toBeNull();
});

it('labels script results by result set', () => {
  render(<ResultsPreview result={{ ...emptyResult, sets: { 0: emptyResult, 1: emptyResult } }} />);
  expect(screen.getAllByRole('option').map(option => option.textContent)).toEqual(['Result 1', 'Result 2']);
});

it('renders duplicate columns, exact large integers, nulls and server messages', () => {
  const result = (fixture as QueryEvent[]).reduce(updateResult, emptyResult);
  const width = vi.spyOn(Element.prototype, 'clientWidth', 'get').mockReturnValue(800);
  const height = vi.spyOn(Element.prototype, 'clientHeight', 'get').mockReturnValue(280);
  try {
    render(<ResultsPreview result={result} source="Local / postgres" />);
    expect(screen.getAllByRole('columnheader', { name: 'value' })).toHaveLength(2);
    expect(screen.getByText('9223372036854775807')).toBeTruthy();
    expect(screen.getByText('NULL')).toBeTruthy();
    expect(result.binary).toEqual([[1, 1]]);
    fireEvent.click(screen.getByRole('button', { name: 'Messages' }));
    expect(screen.getByText('fixture notice')).toBeTruthy();
  } finally { width.mockRestore(); height.mockRestore(); }
});

it('says the query is still running once the preview limit is reached', () => {
  const notice = 'The preview limit is reached. The query is still running; cancel it if you do not need the remaining rows.';
  const running = updateResult({ ...emptyResult, status: 'running' }, { type: 'truncated', runId: 'fixture' });
  const view = render(<ResultsPreview result={running} />);
  expect(screen.getByText(notice).closest('[role="status"]')).toBeTruthy();
  for (const status of ['cancelling', 'cancelled', 'failed', 'succeeded'] as const) {
    view.rerender(<ResultsPreview result={{ ...running, status }} />);
    expect(screen.queryByText(notice)).toBeNull();
  }
});
