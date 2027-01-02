import { describe, expect, it } from 'vitest';
import { readWidgetQueue, readyWidgets } from './dashboard';

const a1 = { id: 'a1', profileId: 'a' };
const a2 = { id: 'a2', profileId: 'a' };
const b1 = { id: 'b1', profileId: 'b' };

describe('A08 dashboard scheduler', () => {
  it('a08_ready_widgets allows two widgets and isolates each profile', () => {
    expect(readyWidgets([a1, a2, b1], [])).toEqual([a1, b1]);
    expect(readyWidgets([a2, b1], [a1])).toEqual([b1]);
    expect(readyWidgets([a2], [a1, b1])).toEqual([]);
  });

  it('lets other widgets finish when one widget fails', async () => {
    const active = new Set<string>();
    const completed: string[] = [];
    let fail: (error: Error) => void = () => {};
    const failing = new Promise<void>((_, reject) => { fail = reject; });
    const finished = readWidgetQueue([a1, a2, b1], new AbortController().signal, async widget => {
      active.add(widget.id);
      if (widget === a1) await failing;
      completed.push(widget.id);
    });
    await Promise.resolve();
    expect([...active]).toEqual(['a1', 'b1']);
    expect(completed).toEqual(['b1']);
    fail(new Error('Query timed out.'));
    await finished;
    expect(completed).toEqual(['b1', 'a2']);
  });
});
