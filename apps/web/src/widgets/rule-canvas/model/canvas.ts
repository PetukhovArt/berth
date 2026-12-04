import { onScopeDispose, shallowRef, watch } from 'vue';
import { parseCanvases, type RuleCanvases } from '../../../entities/rule';
import { BerthCallError, call, describeError, onHubChanged, useOpenWorkspace } from '../../../entities/session';
import { t } from '../../../shared/lib/i18n/i18n';

async function listRuleCanvas(workspace: string | null): Promise<RuleCanvases> {
  const reply = await call({ ListRuleCanvas: { workspace } });
  if (!('Hub' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  const canvases = parseCanvases(reply.Hub.json);
  if (!canvases) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: reply.Hub.json }));
  return canvases;
}

export function useRuleCanvas() {
  const workspace = useOpenWorkspace();
  const canvases = shallowRef<RuleCanvases | null>(null);
  const failure = shallowRef<string | null>(null);
  const loading = shallowRef(false);
  const updatedAt = shallowRef<number | null>(null);
  let generation = 0;

  async function refresh() {
    const mine = ++generation;
    loading.value = true;
    try {
      const next = await listRuleCanvas(workspace.value);
      if (mine !== generation) return;
      canvases.value = next;
      failure.value = null;
      updatedAt.value = Date.now();
    } catch (error) {
      if (mine === generation) failure.value = describeError(error);
    } finally {
      if (mine === generation) loading.value = false;
    }
  }

  watch(workspace, () => void refresh(), { immediate: true });
  onScopeDispose(onHubChanged(() => void refresh()));

  return { canvases, failure, loading, updatedAt, refresh };
}
