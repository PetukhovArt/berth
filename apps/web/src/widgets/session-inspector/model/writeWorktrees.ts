import { computed, shallowRef, toValue, watch, type MaybeRefOrGetter } from 'vue';
import { call, useBerth, type Worktree } from '../../../entities/session';

const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null;

function writeWorktreeIds(folder: unknown): string[] {
  if (!isRecord(folder) || !Array.isArray(folder.entries)) return [];
  return folder.entries.flatMap((entry: unknown) => (isRecord(entry) && entry.mode === 'write' && typeof entry.worktree === 'string' ? [entry.worktree] : []));
}

async function writeGroupOf(worktreeId: string): Promise<string[]> {
  const reply = await call({ ListWorkspaceWorktrees: {} });
  if (!('Hub' in reply)) return [];
  const listed: unknown = JSON.parse(reply.Hub.json);
  if (!isRecord(listed) || !Array.isArray(listed.workspace_worktrees)) return [];
  for (const folder of listed.workspace_worktrees) {
    const ids = writeWorktreeIds(folder);
    if (ids.includes(worktreeId)) return ids;
  }
  return [];
}

export function useWriteWorktrees(worktreeId: MaybeRefOrGetter<string | undefined>, refreshKey: MaybeRefOrGetter<unknown>) {
  const berth = useBerth();
  const ids = shallowRef<string[]>([]);
  let run = 0;

  watch(
    () => [toValue(worktreeId), toValue(refreshKey)] as const,
    async ([id]) => {
      const mine = ++run;
      const next = id ? await writeGroupOf(id).catch(() => []) : [];
      if (mine === run) ids.value = next;
    },
    { immediate: true },
  );

  return computed(() => ids.value.map((id) => berth?.entities.value.worktrees.get(id)).filter((worktree): worktree is Worktree => worktree !== undefined));
}
