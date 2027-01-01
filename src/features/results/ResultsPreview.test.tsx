import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import fixture from '../../../tests/fixtures/ipc/query-events.json';
import type { QueryEvent } from '../../ipc/contracts';
import { LocaleContext } from '../../app/strings';
import { ResultsPreview } from './ResultsPreview';
import { emptyResult, updateResult } from './results';

it('pins the selected result only when loaded and warns about partial or ambiguous comparisons', () => {
  const onPin = vi.fn();
  const selected = { columns: ['id', 'city'], rows: [['1', 'x'], ['2', 'x']] };
  const result = { ...emptyResult, status: 'succeeded' as const, sets: { 0: emptyResult, 1: selected } };
  const view = render(<ResultsPreview result={result} onPin={onPin} />);
  const pin = () => screen.getByRole('button', { name: 'Pin result' }) as HTMLButtonElement;
  expect(pin().disabled).toBe(true);
  fireEvent.change(screen.getByLabelText('Statement result'), { target: { value: '1' } });
  view.rerender(<ResultsPreview result={{ ...result, status: 'running' }} onPin={onPin} />);
  expect(pin().disabled).toBe(true);
  view.rerender(<ResultsPreview result={result} onPin={onPin} />);
  fireEvent.click(pin());
  expect(onPin).toHaveBeenCalledWith(expect.objectContaining(selected));
  const pinned = { ...selected, truncated: true, pinnedAt: 1000 };
  view.rerender(<ResultsPreview result={result} pinned={pinned} onPin={onPin} />);
  expect(screen.getByRole('button', { name: /Pinned/ })).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: 'Compare' }));
  expect(screen.getByText('Only the loaded rows are compared.')).toBeTruthy();
  fireEvent.change(screen.getByLabelText('Match rows by'), { target: { value: '1' } });
  expect(screen.getByText('This column repeats. Choose another column or compare whole rows.')).toBeTruthy();
  fireEvent.change(screen.getByLabelText('Match rows by'), { target: { value: '' } });
  expect(screen.getByText('2 Equal')).toBeTruthy();
  view.rerender(<ResultsPreview result={result} onPin={onPin} />);
  expect(screen.getByRole('button', { name: 'Results' }).getAttribute('aria-pressed')).toBe('true');
});

it('shows the script outcome when a later query is cancelled after a write', () => {
  render(<ResultsPreview result={{ ...emptyResult, status: 'cancelled', sets: { 0: { ...emptyResult, affectedRows: '1' } } }} />);
  expect(screen.getByText('Query cancelled')).toBeTruthy();
  expect(screen.queryByText('Statement completed')).toBeNull();
});

it('keeps the pinned source and warns on a partial result after cancellation', () => {
  const rows = { columns: ['id'], rows: [['1']] };
  render(<ResultsPreview result={{ ...emptyResult, ...rows, status: 'cancelled' }} source="Current server"
    pinned={{ ...rows, source: 'Original server', pinnedAt: 1, truncated: false }} />);
  fireEvent.click(screen.getByRole('button', { name: /Pinned/ }));
  expect(screen.getByText('Original server')).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: 'Compare' }));
  expect(screen.getByText('Only the loaded rows are compared.')).toBeTruthy();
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

it('shows result states in Vietnamese', () => {
  const result = { ...emptyResult, status: 'succeeded' as const, truncated: true, columns: ['id'], rows: [] };
  const show = (value: typeof emptyResult) => <LocaleContext.Provider value="vi-VN"><ResultsPreview result={value} /></LocaleContext.Provider>;
  const view = render(show(result));
  expect(screen.getByRole('group', { name: 'Chế độ xem kết quả' })).toBeTruthy();
  expect(screen.getByTitle('Chỉ hiển thị các hàng xem trước được giữ lại').textContent).toBe('Đã giới hạn');
  expect(screen.getByRole('textbox', { name: 'Lọc các hàng đã tải' })).toBeTruthy();
  expect(screen.getByText('Không có hàng nào.')).toBeTruthy();
  view.rerender(show({ ...result, status: 'running' }));
  expect(screen.getByText('Đang chờ các hàng…')).toBeTruthy();
});
