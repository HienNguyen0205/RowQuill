import { expect, it, vi } from 'vitest';
import type * as Monaco from 'monaco-editor/editor';
import * as ipc from '../../ipc/client';
import { registerCompletion } from './completion';

vi.mock('../../ipc/client', () => ({
  desktopAvailable: true,
  catalogRevision: vi.fn(async () => 1),
  completeSql: vi.fn(),
}));

it('asks again while the list is cut', async () => {
  let provider!: Monaco.languages.CompletionItemProvider;
  const monaco = {
    Range: class {},
    languages: {
      CompletionItemKind: { Keyword: 0, Reference: 1 },
      registerCompletionItemProvider: (_language: string[], implementation: typeof provider) => { provider = implementation; },
    },
  } as unknown as typeof Monaco;
  const position = { lineNumber: 1, column: 1 } as Monaco.Position;
  const model = {
    getWordUntilPosition: () => ({ startColumn: 1, endColumn: 1 }),
    getLineContent: () => '', getVersionId: () => 1, getValue: () => '', getOffsetAt: () => 0,
    isDisposed: () => false, getPositionAt: () => position,
  } as unknown as Monaco.editor.ITextModel;
  const token = { isCancellationRequested: false } as Monaco.CancellationToken;
  const context = { triggerKind: 0 } as Monaco.languages.CompletionContext;
  registerCompletion(monaco, () => 'connection', () => 'postgres', () => true);
  for (const count of [149, 150]) {
    vi.mocked(ipc.completeSql).mockResolvedValue(Array.from({ length: count }, (_, i) => ({
      label: `table_${i}`, insertText: `table_${i}`, kind: 'table', startUtf16: 0, endUtf16: 0,
    })));
    const result = await provider.provideCompletionItems(model, position, context, token);
    expect(result?.incomplete).toBe(count === 150);
  }
});
