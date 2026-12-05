import { computed, onScopeDispose, shallowRef, watch } from 'vue';
import type { DockviewPanelApi } from 'dockview-vue';
import { parseCanvases, parseRun, withRun, type RuleCanvases, type RuleRun } from '../../../entities/rule';
import { BerthCallError, call, describeError, onHubChanged, onRuleRun, onRulesChanged, useBerth, useOpenTeamWorkspace, useOpenWorkspace } from '../../../entities/session';
import { t } from '../../../shared/lib/i18n/i18n';

const CHANGE_DELAY_MS = 400;
const SLOW_REFETCH_MS = 60_000;

type HeardRun = { hub: string; rule: string; run: RuleRun };

async function listRuleCanvas(workspace: string | null): Promise<RuleCanvases> {
  const reply = await call({ ListRuleCanvas: { workspace } });
  if (!('Hub' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  const canvases = parseCanvases(reply.Hub.json);
  if (!canvases) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: reply.Hub.json }));
  return canvases;
}

function withHeard(canvases: RuleCanvases, heard: readonly HeardRun[]): RuleCanvases {
  return heard.reduce((current, each) => withRun(current, each.hub, each.rule, each.run) ?? current, canvases);
}

export function useRuleCanvas(panel?: DockviewPanelApi) {
  const workspace = useOpenWorkspace();
  const team = useOpenTeamWorkspace();
  const berth = useBerth();
  const scope = computed(() => (team.value ? `team:${team.value.id}:${team.value.hubProjects.join(',')}` : workspace.value));
  const canvases = shallowRef<RuleCanvases | null>(null);
  const failure = shallowRef<string | null>(null);
  const loading = shallowRef(false);
  const updatedAt = shallowRef<number | null>(null);
  const behind = computed(() => berth !== null && berth.connection.value.state !== 'connected');
  let generation = 0;
  let heard: HeardRun[] = [];
  let missed = false;
  let changeTimer: ReturnType<typeof setTimeout> | undefined;

  async function refresh() {
    const mine = ++generation;
    heard = [];
    loading.value = true;
    try {
      const teamScope = team.value;
      const next = await listRuleCanvas(teamScope ? null : workspace.value);
      if (mine !== generation) return;
      const shown = teamScope ? { ...next, hubProjects: teamScope.hubProjects } : next;
      canvases.value = withHeard(shown, heard);
      heard = [];
      failure.value = null;
      updatedAt.value = Date.now();
    } catch (error) {
      if (mine === generation) failure.value = describeError(error);
    } finally {
      if (mine === generation) loading.value = false;
    }
  }

  const hidden = () => document.visibilityState !== 'visible' || (panel !== undefined && !panel.isVisible);

  function refetch() {
    if (hidden()) missed = true;
    else void refresh();
  }

  function catchUp() {
    if (!missed || hidden()) return;
    missed = false;
    void refresh();
  }

  function heardRun(hub: string, rule: string, runJson: string) {
    const run = parseRun(runJson);
    if (!run || !canvases.value) return;
    const next = withRun(canvases.value, hub, rule, run);
    if (!next) return;
    if (loading.value) heard.push({ hub, rule, run });
    canvases.value = next;
  }

  function heardChange() {
    if (changeTimer !== undefined) return;
    changeTimer = setTimeout(() => {
      changeTimer = undefined;
      refetch();
    }, CHANGE_DELAY_MS);
  }

  watch(scope, () => void refresh(), { immediate: true });
  watch(behind, (lost, wasLost) => {
    if (wasLost && !lost) refetch();
  });
  const slowRefetch = setInterval(() => {
    if (canvases.value?.team?.canvas) refetch();
  }, SLOW_REFETCH_MS);
  const shown = panel?.onDidVisibilityChange((event) => {
    if (event.isVisible) catchUp();
  });
  document.addEventListener('visibilitychange', catchUp);
  const stopHub = onHubChanged(refetch);
  const stopRuns = onRuleRun(heardRun);
  const stopChanges = onRulesChanged(heardChange);
  onScopeDispose(() => {
    stopHub();
    stopRuns();
    stopChanges();
    shown?.dispose();
    document.removeEventListener('visibilitychange', catchUp);
    clearInterval(slowRefetch);
    clearTimeout(changeTimer);
  });

  return { canvases, failure, loading, updatedAt, behind, scope, refresh };
}
