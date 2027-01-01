import { expect, it, vi } from 'vitest';
import type * as Monaco from 'monaco-editor/editor';
import * as ipc from '../../ipc/client';
import { acceptDiagnostics, registerSqlActions, type EditorStamp } from './lint';

vi.mock('../../ipc/client', () => ({ catalogRevision: vi.fn(async () => 1), inspectSql: vi.fn() }));

it('e02_accept_diagnostics discards analyses after any editor or catalog scope change', () => {
  const sent: EditorStamp = { modelUri: 'inmemory://model/1', modelVersion: 3, connectionId: 'local', catalogGeneration: 4, engine: 'postgres', catalogEpoch: 0 };
  expect(acceptDiagnostics(sent, { ...sent })).toBe(true);
  expect(acceptDiagnostics(sent, { ...sent, modelVersion: 4 })).toBe(false);
  expect(acceptDiagnostics(sent, { ...sent, modelUri: 'inmemory://model/2' })).toBe(false);
  expect(acceptDiagnostics(sent, { ...sent, connectionId: 'remote' })).toBe(false);
  expect(acceptDiagnostics(sent, { ...sent, catalogGeneration: 5 })).toBe(false);
  expect(acceptDiagnostics(sent, { ...sent, catalogEpoch: 1 })).toBe(false);
  expect(acceptDiagnostics(sent, { ...sent, engine: 'mysql' })).toBe(false);
});

it('e03 reopens a quick fix that the editor cancelled, unless the caret moved', async () => {
  let provider!: Monaco.languages.CodeActionProvider;
  const monaco = {
    editor: { registerCommand: () => ({ dispose() {} }) },
    languages: { CodeActionTriggerType: { Invoke: 1, Auto: 2 },
      registerCodeActionProvider: (_language: string[], implementation: typeof provider) => { provider = implementation; } },
  } as unknown as typeof Monaco;
  let caret = 3;
  const model = { uri: 'model', getVersionId: () => 1, getValue: () => 'SELECT 1', isDisposed: () => false, getOffsetAt: (offset: number) => offset };
  const run = vi.fn();
  const widget = { getId: () => '1', getModel: () => model, hasTextFocus: () => true, trigger: run,
    getSelection: () => ({ getStartPosition: () => caret }) } as unknown as Monaco.editor.IStandaloneCodeEditor;
  registerSqlActions(monaco, widget, () => ({}), () => {}, text => text);
  const edit = { startUtf16: 0, endUtf16: 1, original: 'S', replacement: 's' };
  const inspect = vi.mocked(ipc.inspectSql).mockResolvedValue({ issues: [{ startUtf16: 0, endUtf16: 1, fixes: [{ label: 'Fix', edits: [edit] }] }] } as never);
  const ask = (cancelled: boolean) => provider.provideCodeActions(model as never, { getStartPosition: () => 3 } as never,
    { trigger: 1, markers: [] } as never, { isCancellationRequested: cancelled } as never) as Promise<Monaco.languages.CodeActionList | undefined>;
  expect(await ask(true)).toBeUndefined();
  expect(run).toHaveBeenCalledTimes(1);
  expect((await ask(false))?.actions.map(action => action.title)).toEqual(['Fix']);
  expect(inspect).toHaveBeenCalledTimes(1);
  caret = 5;
  await ask(true);
  expect(run).toHaveBeenCalledTimes(1);
});
