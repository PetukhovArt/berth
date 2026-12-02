import { computed, shallowRef, watch } from 'vue';
import { BerthCallError, call, isActive, useBerth, type WorktreeOverlaps } from '../../../entities/session';
import { t } from '../../../shared/lib/i18n/i18n';
import { createScope, visibleInterval } from '../../../shared/lib/scope';

type Overlap = { names: string[]; modules: string[] };

const REFRESH_MS = 30_000;

const byWorktree = shallowRef<ReadonlyMap<string, WorktreeOverlaps>>(new Map());

async function readOverlaps(): Promise<WorktreeOverlaps[]> {
  const reply = await call({ GetOverlaps: { worktree: null } });
  if (!('Overlaps' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  return reply.Overlaps.overlaps;
}

function overlapOf(found: WorktreeOverlaps | undefined): Overlap | undefined {
  if (!found?.overlaps.length) return undefined;
  const names = new Set(found.overlaps.map((other) => (other.member ? `${other.agent} (${other.member})` : other.agent)));
  const modules = new Set(found.overlaps.flatMap((other) => other.modules));
  return { names: [...names], modules: [...modules].sort() };
}

const overlaps = computed(() => {
  const result = new Map<string, Overlap>();
  const berth = useBerth();
  if (!berth) return result;
  for (const agent of berth.entities.value.agents.values()) {
    if (!isActive(agent)) continue;
    const overlap = overlapOf(byWorktree.value.get(agent.worktree_id));
    if (overlap) result.set(agent.id, overlap);
  }
  return result;
});

export const useOverlaps = () => overlaps;

export function initOverlaps(): () => void {
  const scope = createScope();
  const berth = useBerth();
  if (!berth) return () => scope.dispose();
  let running = false;

  const refresh = async () => {
    if (running) return;
    running = true;
    try {
      const found = await readOverlaps().catch(() => null);
      if (found && !scope.disposed) byWorktree.value = new Map(found.map((entry) => [entry.worktree, entry]));
    } finally {
      running = false;
    }
  };

  const signature = computed(() =>
    [...berth.entities.value.agents.values()]
      .filter(isActive)
      .map((agent) => agent.worktree_id)
      .sort()
      .join('\n'),
  );
  scope.add(watch([signature, () => berth.connection.value.state], () => void refresh(), { immediate: true }));
  visibleInterval(scope, REFRESH_MS, () => void refresh());
  return () => scope.dispose();
}
