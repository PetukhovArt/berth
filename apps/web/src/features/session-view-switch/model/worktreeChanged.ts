import { shallowRef } from 'vue';
import { worktreeChanges } from '../../../shared/api/fs';
import { Lru } from '../../../shared/lib/lru';

const TTL_MS = 5_000;
const LIMIT = 200;
const requests = new Lru<string, number>(LIMIT);
type ChangeSummary = { files: number; additions: number; deletions: number };
const known = shallowRef<ReadonlyMap<string, ChangeSummary>>(new Map());

export const changesSummary = (path: string) => known.value.get(path);
export const hasChanges = (path: string): boolean => (changesSummary(path)?.files ?? 0) > 0;

export function lookupChanges(path: string): void {
  const at = Date.now();
  if (at - (requests.get(path) ?? 0) < TTL_MS) return;
  requests.set(path, at);
  void worktreeChanges(path).then(
    (files) => {
      if (requests.peek(path) !== at) return;
      const summary = files.reduce((total, file) => ({ files: total.files + 1, additions: total.additions + file.additions, deletions: total.deletions + file.deletions }), { files: 0, additions: 0, deletions: 0 });
      const previous = changesSummary(path);
      if (previous?.files === summary.files && previous.additions === summary.additions && previous.deletions === summary.deletions) return;
      const next = new Map(known.value);
      next.delete(path);
      next.set(path, summary);
      for (const oldest of next.keys()) {
        if (next.size <= LIMIT) break;
        next.delete(oldest);
      }
      known.value = next;
    },
    () => undefined,
  );
}
