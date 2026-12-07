import { onScopeDispose, shallowRef, watch } from 'vue';
import type { DockviewPanelApi } from 'dockview-vue';
import { MAP_CALL, parseWorkMap, type WorkMap } from '../../../entities/work';
import { BerthCallError, call, describeError, useOpenWorkspace } from '../../../entities/session';
import { t } from '../../../shared/lib/i18n/i18n';

const REFETCH_MS = 60_000;

async function readWorkMap(workspace: string | null): Promise<WorkMap> {
  const reply = await call({ Tracker: { call_json: MAP_CALL, agent: null, workspace } });
  if (!('Hub' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  const map = parseWorkMap(reply.Hub.json);
  if (!map) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: reply.Hub.json }));
  return map;
}

export function useWorkMap(panel?: DockviewPanelApi) {
  const workspace = useOpenWorkspace();
  const map = shallowRef<WorkMap | null>(null);
  const failure = shallowRef<string | null>(null);
  const loading = shallowRef(false);
  const updatedAt = shallowRef<number | null>(null);
  let generation = 0;

  async function refresh() {
    const mine = ++generation;
    loading.value = true;
    try {
      const next = await readWorkMap(workspace.value);
      if (mine !== generation) return;
      map.value = next;
      failure.value = null;
      updatedAt.value = Date.now();
    } catch (error) {
      if (mine === generation) failure.value = describeError(error);
    } finally {
      if (mine === generation) loading.value = false;
    }
  }

  const hidden = () => document.visibilityState !== 'visible' || (panel !== undefined && !panel.isVisible);
  watch(workspace, () => void refresh(), { immediate: true });
  const timer = setInterval(() => {
    if (!hidden()) void refresh();
  }, REFETCH_MS);
  const shown = panel?.onDidVisibilityChange((event) => {
    if (event.isVisible) void refresh();
  });
  onScopeDispose(() => {
    clearInterval(timer);
    shown?.dispose();
  });

  return { map, failure, loading, updatedAt, refresh };
}
