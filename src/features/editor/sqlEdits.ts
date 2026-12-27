import type { SqlEdit } from '../../ipc/contracts';

export function applySqlEdits(text: string, edits: readonly SqlEdit[]) {
  let end = 0;
  const parts: string[] = [];
  for (const edit of edits) {
    if (!Number.isInteger(edit.startUtf16) || !Number.isInteger(edit.endUtf16) || edit.startUtf16 < end ||
        edit.endUtf16 <= edit.startUtf16 || edit.endUtf16 > text.length ||
        text.slice(edit.startUtf16, edit.endUtf16) !== edit.original) return undefined;
    parts.push(text.slice(end, edit.startUtf16), edit.replacement);
    end = edit.endUtf16;
  }
  return parts.join('') + text.slice(end);
}
