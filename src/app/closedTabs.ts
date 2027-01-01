import type { WorkspaceDraft } from '../ipc/contracts';
import { draftOf } from './workspaceModel';

const tabLimit = 10;
const byteLimit = 5 * 1024 * 1024;
const encoder = new TextEncoder();

export type ClosedDraft = WorkspaceDraft & { diskRevision?: string };

function bytes(draft: ClosedDraft) {
  const savedText = draft.savedText === draft.text ? '' : draft.savedText;
  return [draft.id, draft.title, draft.connectionId, draft.text, savedText, draft.path ?? '', draft.eol, draft.diskRevision ?? '']
    .reduce((length, value) => length + encoder.encode(value).byteLength, 0);
}

export function pushClosed(stack: ClosedDraft[], draft: ClosedDraft): ClosedDraft[] {
  if (draft.table || draft.preview || bytes(draft) > byteLimit) return stack;
  const next = [{ ...draftOf(draft), referenceFilters: undefined, diskRevision: draft.diskRevision }, ...stack].slice(0, tabLimit);
  let budget = byteLimit;
  const overflow = next.findIndex(item => (budget -= bytes(item)) < 0);
  return overflow === -1 ? next : next.slice(0, overflow);
}
