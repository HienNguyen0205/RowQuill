import { act, renderHook, waitFor } from '@testing-library/react';
import { beforeEach, expect, it, vi } from 'vitest';
import * as ipc from '../ipc/client';
import type { ProductivitySettings } from '../ipc/contracts';
import { emptyResult } from '../features/results/results';
import { defaultLayout, type ConsoleTab } from './workspaceModel';
import { useWorkspacePersistence } from './useWorkspacePersistence';

vi.mock('../ipc/client', () => ({
  desktopAvailable: true,
  restoreWorkspace: vi.fn(),
  saveWorkspace: vi.fn(),
  productivitySettings: vi.fn(),
  saveProductivitySettings: vi.fn(),
}));

const settings: ProductivitySettings = { snippets: [], bookmarks: [], keymap: {} };
const tab: ConsoleTab = {
  id: 'one', title: 'Console 1', connectionId: '', text: 'SELECT 1', savedText: 'SELECT 1',
  eol: '\n', selection: { anchorUtf16: 0, focusUtf16: 0 }, result: emptyResult,
};
const notify = vi.fn();
const restore = vi.fn();
const render = () => renderHook(
  ({ tabs }) => useWorkspacePersistence({ activeId: 'one', tabs, layout: defaultLayout, restore, notify }),
  { initialProps: { tabs: [tab] } },
);
const setVietnamese = (previous: ProductivitySettings): ProductivitySettings => ({ ...previous, locale: 'vi-VN' });

beforeEach(() => {
  vi.resetAllMocks();
  vi.mocked(ipc.restoreWorkspace).mockResolvedValue(null);
  vi.mocked(ipc.productivitySettings).mockResolvedValue(settings);
  vi.mocked(ipc.saveWorkspace).mockResolvedValue(undefined);
  vi.mocked(ipc.saveProductivitySettings).mockResolvedValue(undefined);
});

it('never overwrites a workspace it could not read', async () => {
  vi.mocked(ipc.restoreWorkspace).mockRejectedValue({ message: 'Unreadable workspace' });
  const { result, rerender } = render();
  const losesSql = result.current.losesSql;
  await waitFor(() => expect(result.current.ready).toBe(true));
  expect(losesSql()).toBe(false);
  rerender({ tabs: [{ ...tab, text: 'SELECT 2' }] });
  expect(losesSql()).toBe(true);
  await new Promise(resolve => window.setTimeout(resolve, 400));
  await result.current.flush();
  expect(ipc.saveWorkspace).not.toHaveBeenCalled();
  rerender({ tabs: [{ ...tab, text: 'SELECT 2', preview: true }] });
  expect(losesSql()).toBe(false);
});

it('never overwrites settings it could not read', async () => {
  vi.mocked(ipc.productivitySettings).mockRejectedValue(new Error('Unreadable settings'));
  const { result } = render();
  await waitFor(() => expect(notify).toHaveBeenCalledWith(expect.stringContaining('could not read')));
  act(() => result.current.updateSettings(setVietnamese));
  expect(result.current.settings.locale).toBe('vi-VN');
  await result.current.flush();
  expect(ipc.saveProductivitySettings).not.toHaveBeenCalled();
});

it('replays an early change over the loaded settings', async () => {
  let finish!: (value: ProductivitySettings) => void;
  vi.mocked(ipc.productivitySettings).mockReturnValue(new Promise(resolve => { finish = resolve; }));
  const { result } = render();
  act(() => result.current.updateSettings(setVietnamese));
  const snippets: ProductivitySettings['snippets'] = [{ id: 'one', title: 'Example', sql: 'SELECT 1' }];
  await act(async () => finish({ ...settings, snippets }));
  expect(result.current.settings).toEqual({ ...settings, snippets, locale: 'vi-VN' });
  expect(ipc.saveProductivitySettings).toHaveBeenCalledTimes(1);
});

it('returns to the stored settings when the new ones are too large', async () => {
  vi.mocked(ipc.saveProductivitySettings).mockRejectedValue({ code: 'settings_size', message: 'Too large' });
  const { result } = render();
  await waitFor(() => expect(result.current.settings).toBe(settings));
  await act(async () => result.current.updateSettings(setVietnamese));
  expect(result.current.settings).toBe(settings);
  expect(notify).toHaveBeenCalled();
  await result.current.flush();
  expect(ipc.saveProductivitySettings).toHaveBeenCalledTimes(1);
});

it('keeps a change when saving fails for another reason', async () => {
  vi.mocked(ipc.saveProductivitySettings).mockRejectedValue({ code: 'settings_write', message: 'Write failed' });
  const { result } = render();
  await waitFor(() => expect(result.current.settings).toBe(settings));
  await act(async () => result.current.updateSettings(setVietnamese));
  expect(result.current.settings.locale).toBe('vi-VN');
  expect(notify).toHaveBeenCalled();
});
