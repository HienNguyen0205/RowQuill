import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import * as ipc from '../ipc/client';
import { errorMessage, type ProductivitySettings, type WorkspaceLayout, type WorkspaceSnapshot } from '../ipc/contracts';
import { localizeMessage, type Locale } from './strings';
import { draftOf, sameWorkspace, workspaceWriter, type ConsoleTab } from './workspaceModel';

const emptySettings: ProductivitySettings = { snippets: [], bookmarks: [], keymap: {} };
type UpdateSettings = (previous: ProductivitySettings) => ProductivitySettings;

interface Options {
  activeId: string;
  tabs: ConsoleTab[];
  layout: WorkspaceLayout;
  restore(snapshot: WorkspaceSnapshot): void;
  notify(message: string): void;
}

export function useWorkspacePersistence({ activeId, tabs, layout, restore, notify }: Options) {
  const [ready, setReady] = useState(!ipc.desktopAvailable);
  const [settingsReady, setSettingsReady] = useState(!ipc.desktopAvailable);
  const [settings, setSettings] = useState(emptySettings);
  const workspace = useRef<WorkspaceSnapshot | undefined>(undefined);
  const timer = useRef<number | undefined>(undefined);
  const canPersist = useRef(true);
  const latestTabs = useRef(tabs);
  const callbacks = useRef({ restore, notify });
  const writeWorkspace = useRef(workspaceWriter(ipc.saveWorkspace));
  const writeSettings = useRef(workspaceWriter(ipc.saveProductivitySettings));
  const current = useRef(emptySettings);
  const stored = useRef(emptySettings);
  const phase = useRef<'loading' | 'loaded' | 'failed'>('loading');
  const earlyUpdates = useRef<UpdateSettings[]>([]);
  const readSettings = useRef<Promise<void> | undefined>(undefined);
  const writing = useRef<{ next: ProductivitySettings; result: Promise<void> } | undefined>(undefined);

  useLayoutEffect(() => {
    callbacks.current = { restore, notify };
    latestTabs.current = tabs;
  }, [restore, notify, tabs]);

  function locale(): Locale {
    return current.current.locale ?? 'en-US';
  }

  function report(error: unknown) {
    callbacks.current.notify(localizeMessage(errorMessage(error), locale()));
  }

  function publish(next: ProductivitySettings) {
    current.current = next;
    setSettings(next);
  }

  function saveSettings(next: ProductivitySettings) {
    if (writing.current?.next === next) return writing.current.result;
    const result = writeSettings.current(next).then(() => {
      stored.current = next;
    }).catch((error: unknown) => {
      if ((error as {code?: string} | null)?.code !== 'settings_size') throw error;
      if (current.current === next) publish(stored.current);
      report(error);
    }).finally(() => {
      if (writing.current?.result === result) writing.current = undefined;
    });
    writing.current = { next, result };
    return result;
  }

  useEffect(() => {
    if (!ipc.desktopAvailable) return;
    let active = true;
    void ipc.restoreWorkspace().then(snapshot => {
      if (!active || !snapshot) return;
      workspace.current = snapshot;
      callbacks.current.restore(snapshot);
      if (snapshot.hiddenDrafts) {
        callbacks.current.notify(localizeMessage('A data masking change hid some drafts. Review them in Connection safety.', locale()));
      }
    }).catch(error => {
      if (active) {
        canPersist.current = false;
        report(error);
      }
    }).finally(() => { if (active) setReady(true); });
    return () => { active = false; window.clearTimeout(timer.current); };
  }, []);

  useEffect(() => {
    if (!ipc.desktopAvailable) return;
    let active = true;
    readSettings.current = ipc.productivitySettings().then(saved => {
      if (!active) return;
      phase.current = 'loaded';
      setSettingsReady(true);
      stored.current = saved;
      const updates = earlyUpdates.current;
      earlyUpdates.current = [];
      const next = updates.reduce((previous, update) => update(previous), saved);
      publish(next);
      if (next !== saved) void saveSettings(next).catch(report);
    }, () => {
      if (!active) return;
      phase.current = 'failed';
      setSettingsReady(true);
      earlyUpdates.current = [];
      callbacks.current.notify(localizeMessage('RowQuill could not read your saved snippets and shortcuts. Changes in this session will not be saved.', locale()));
    });
    return () => { active = false; };
  }, []);

  useLayoutEffect(() => {
    if (!ready || !canPersist.current || !ipc.desktopAvailable) return;
    const snapshot = { activeId, tabs: tabs.map(draftOf), layout };
    if (sameWorkspace(workspace.current, snapshot)) return;
    workspace.current = snapshot;
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => void writeWorkspace.current(snapshot).catch(report), 350);
  }, [ready, activeId, tabs, layout]);

  function updateSettings(update: UpdateSettings) {
    const next = update(current.current);
    publish(next);
    if (!ipc.desktopAvailable) return;
    if (phase.current === 'loading') earlyUpdates.current.push(update);
    if (phase.current === 'loaded') void saveSettings(next).catch(report);
  }

  function losesSql() {
    return !canPersist.current && latestTabs.current.some(tab => !tab.table && !tab.preview && tab.text !== tab.savedText);
  }

  async function flush() {
    if (!ipc.desktopAvailable) return;
    window.clearTimeout(timer.current);
    if (canPersist.current && workspace.current) await writeWorkspace.current(workspace.current);
    if (phase.current === 'loading' && earlyUpdates.current.length) await readSettings.current;
    if (phase.current === 'loaded' && (writing.current || current.current !== stored.current)) await saveSettings(current.current);
  }

  return { ready, settingsReady, settings, locale, updateSettings, losesSql, flush };
}
