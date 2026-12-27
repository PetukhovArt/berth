<script setup lang="ts">
import '@vue-flow/core/dist/style.css';
import { computed, nextTick, onMounted, onScopeDispose, ref, shallowRef, useId, watch } from 'vue';
import { Handle, MarkerType, Position, useVueFlow, VueFlow } from '@vue-flow/core';
import { describeError, LaunchModelEffortPicker, openChannelFor, onRuleRun } from '../../../entities/session';
import { loadRouter, newTarget, ROUTE_KINDS, saveRouter, setStageChain, type ChainEntry, type PreReviewExecutor, type RouterDraft } from '../../../features/edit-router';
import { openSettings } from '../../../shared/model/nav';
import { t } from '../../../shared/lib/i18n/i18n';
import { ArrowDown, ArrowUp, Plus, Trash2 } from '../../../shared/ui/icons';
import { VButton, VMessage, VSelect, VTag, VToggleSwitch, VIconButton } from '../../../shared/ui/kit';
import { useIntakes, type FactoryProjectConfig } from '../model/intake';
import { selectedProject } from '../model/preview';
import type { FactoryItem } from '../model/factory';
import FactoryProjectDialog from './FactoryProjectDialog.vue';

const props = defineProps<{ items: FactoryItem[] }>();
const emit = defineEmits<{ refresh: [] }>();
const { rows, blueprints, busy, error, refresh, toggle, configureProject } = useIntakes();

const installed = computed(() => rows.value.filter(row => row.entry));
const available = computed(() => rows.value.filter(row => !row.inFactory));
const project = computed(() => installed.value.find(row => row.id === selectedProject.value) ?? installed.value[0]);
const entry = computed(() => project.value?.entry);
const roles = computed(() => entry.value?.coordinator.follow_roles?.roles ?? []);
const lite = ref(true);
const hasLite = computed(() => roles.value.some(role => role.state === 'lite_plan'));
watch(() => project.value?.profile, (profile) => {
  if (profile) lite.value = profile === 'lite';
}, { immediate: true });

const blueprint = computed(() => blueprints.value.find(bp => bp.revision === entry.value?.source.revision)?.blueprint);
const stateName = (id: string) => id.replace(/[^A-Za-z0-9]/gu, '_').toLowerCase();
const visibleRoles = computed(() => {
  if (!hasLite.value) return roles.value;
  const paths = new Map(roles.value.map(role => [role.state, role.exits?.flatMap(exit => exit.to ?? []) ?? []]));
  for (const gate of blueprint.value?.gates ?? []) {
    paths.set(stateName(gate.state), [stateName(gate.approve), stateName(gate.reject)]);
  }
  function reachable(start: string) {
    const seen = new Set([start]);
    for (const id of seen) {
      for (const next of paths.get(id) ?? []) seen.add(next);
    }
    return seen;
  }
  const first = blueprint.value?.events.find(event => event.on === 'ticket.taken')?.to ?? 'triage';
  const litePath = reachable(stateName(first === 'triage' ? 'lite-plan' : first));
  const fullPath = reachable('triage');
  return roles.value.filter(({ state }) => {
    if (litePath.has(state) || fullPath.has(state)) return (lite.value ? litePath : fullPath).has(state);
    return state.startsWith('lite_') === lite.value;
  });
});
const items = computed(() => {
  const tracker = entry.value?.source.tracker;
  if (!tracker) return [];
  return props.items.filter(item => item.key.startsWith(`${tracker}#`) || item.key.startsWith(`${tracker}-`));
});

const flowId = useId();
const { fitView, dimensions } = useVueFlow(flowId);
const expanded = ref(false);
const selectedStageId = ref<string | null>(null);

const routerDraft = shallowRef<RouterDraft | null>(null);
const routerBusy = shallowRef(false);
const routerError = shallowRef('');
const routerSaved = shallowRef(false);
const stageChain = ref<ChainEntry[]>([]);
const preReviewExecutor = ref<PreReviewExecutor>('cli');

const configOpen = ref(false);
const configAdding = ref(false);
const configProjectId = ref<string | null>(null);

const kindOptions = ROUTE_KINDS.map(value => ({ value, label: value }));
const reviewerOptions = computed(() => [
  { value: 'cli' as PreReviewExecutor, label: t('factory.preview.session') },
  { value: 'external' as PreReviewExecutor, label: t('factory.preview.external') },
]);

function isPreReviewStage(id: string) {
  return id === 'pre_review' || id === 'lite_pre_review';
}

function cloneChain(entries: ChainEntry[] | undefined): ChainEntry[] {
  return (entries ?? []).map(item => ({ ...item }));
}

function formatEntry(target: ChainEntry): string {
  return [target.kind, target.model, target.effort].filter(Boolean).join(' · ');
}

function effectiveRouteFor(stageId: string, roleName?: string): { label: string; source: 'stage' | 'role' | 'router' | 'coordinator' | 'external' | 'blueprint' } {
  const agent = blueprint.value?.stages.find(stage => stage.state && stateName(stage.state) === stageId)?.['x-berth']?.agent;
  if (agent) return { label: [agent.harness, agent.model, agent.effort].filter(Boolean).join(' · '), source: 'blueprint' };
  const draft = routerDraft.value;
  if (isPreReviewStage(stageId) && draft?.preReviewExecutor === 'external') {
    return { label: draft.externalReviewer.label || t('factory.preview.external'), source: 'external' };
  }
  const direct = draft?.stages[stageId] ?? (stageId === 'lite_pre_review' ? draft?.stages.pre_review : undefined);
  if (direct?.[0]) return { label: formatEntry(direct[0]), source: 'stage' };
  const byRole = roleName ? draft?.roles[roleName] : undefined;
  if (byRole?.[0]) return { label: formatEntry(byRole[0]), source: 'role' };
  if (draft?.fallback[0]) return { label: formatEntry(draft.fallback[0]), source: 'router' };
  const coord = entry.value?.coordinator;
  const fallbackLabel = [coord?.harness, coord?.model, coord?.effort].filter(Boolean).join(' · ');
  return { label: fallbackLabel || t('factory.control.routerDefault'), source: 'coordinator' };
}

function syncStageEditor() {
  const id = selectedStageId.value;
  const draft = routerDraft.value;
  if (!id || !draft) {
    stageChain.value = [];
    preReviewExecutor.value = 'cli';
    return;
  }
  stageChain.value = cloneChain(draft.stages[id]);
  preReviewExecutor.value = draft.preReviewExecutor ?? 'cli';
  routerSaved.value = false;
  routerError.value = '';
}

async function fetchRouter() {
  routerBusy.value = true;
  routerError.value = '';
  try {
    const loaded = await loadRouter();
    routerDraft.value = loaded.draft;
    syncStageEditor();
  } catch (reason) {
    routerError.value = describeError(reason);
  } finally {
    routerBusy.value = false;
  }
}

onMounted(() => { void fetchRouter(); });

function fit() {
  void nextTick(() => requestAnimationFrame(() => { void fitView({ padding: 0.18, maxZoom: 1.55 }); }));
}
watch([dimensions, expanded, lite, entry, selectedStageId], fit);
watch([selectedStageId, routerDraft], syncStageEditor);
watch([project, lite], () => { selectedStageId.value = null; });

function reload() {
  void refresh();
  void fetchRouter();
  emit('refresh');
}

let timer: ReturnType<typeof setTimeout> | undefined;
const unsubscribe = onRuleRun(() => {
  if (timer) return;
  timer = setTimeout(() => { timer = undefined; emit('refresh'); }, 500);
});
onScopeDispose(() => { unsubscribe(); clearTimeout(timer); });

const graph = computed(() => {
  const stages = visibleRoles.value;
  const paths = stages.flatMap(stage => (stage.exits ?? []).flatMap(exit => exit.to
    ? [{ source: stage.state, target: exit.to, condition: [exit.when?.in?.join(' / '), exit.rounds && '×' + exit.rounds].filter(Boolean).join(' ') }]
    : []));
  const states = new Set(stages.map(stage => stage.state));
  for (const path of paths) states.add(path.target);
  const ordered = new Set<string>();
  for (const state of states) {
    if (ordered.has(state)) continue;
    const pending = [state];
    for (const current of pending) {
      if (ordered.has(current)) continue;
      ordered.add(current);
      for (const path of paths) if (path.source === current) pending.push(path.target);
    }
  }
  const ids = [...ordered];
  const nodes = ids.map((id, index) => {
    const role = stages.find(stage => stage.state === id);
    const row = Math.floor(index / 3);
    const reverse = row % 2 !== 0;
    const column = index % 3;
    const position = { x: (reverse ? 2 - column : column) * 375, y: row * 220 };
    const matching = items.value.filter(item => item.state === id);
    const routeInfo = role ? effectiveRouteFor(id, role.role) : null;
    return {
      id, position, type: 'stage',
      data: {
        role: role?.role,
        route: routeInfo,
        items: matching,
        reverse,
        number: index + 1,
        selected: selectedStageId.value === id,
        waiting: matching.some(item => item.waiting),
      },
    };
  });
  const edges = paths.map(({ source, target, condition }, index) => {
    const back = ids.indexOf(target) <= ids.indexOf(source);
    return {
      id: String(index), source, target, type: 'smoothstep', markerEnd: MarkerType.ArrowClosed,
      sourceHandle: back ? 'return' : 'out', targetHandle: back ? 'back' : 'in',
      label: condition, labelStyle: { fill: 'var(--vr-color-text)' }, labelBgStyle: { fill: 'var(--vr-color-canvas)' },
      style: back ? { stroke: 'var(--vr-status-feedback)', strokeDasharray: '5 4' } : { stroke: 'var(--vr-color-text-muted)' },
    };
  });
  return { nodes, edges };
});

const selectedStage = computed(() => {
  const id = selectedStageId.value;
  if (!id) return null;
  const role = visibleRoles.value.find(stage => stage.state === id);
  const matching = items.value.filter(item => item.state === id);
  return {
    id,
    title: id.replaceAll('_', ' '),
    role: role?.role ?? '',
    exits: role?.exits ?? [],
    items: matching,
    route: role ? effectiveRouteFor(id, role.role) : null,
    isPreReview: isPreReviewStage(id),
  };
});

function moveTarget(index: number, by: number) {
  const to = index + by;
  if (to < 0 || to >= stageChain.value.length) return;
  const [item] = stageChain.value.splice(index, 1);
  if (item) stageChain.value.splice(to, 0, item);
}

async function saveStageRoute() {
  const draft = routerDraft.value;
  const stage = selectedStage.value;
  if (!draft || !stage || routerBusy.value) return;
  routerBusy.value = true;
  routerError.value = '';
  routerSaved.value = false;
  try {
    setStageChain(draft, stage.id, cloneChain(stageChain.value));
    if (stage.isPreReview) draft.preReviewExecutor = preReviewExecutor.value;
    const saved = await saveRouter(draft);
    routerDraft.value = saved.draft;
    syncStageEditor();
    routerSaved.value = true;
  } catch (reason) {
    routerError.value = describeError(reason);
  } finally {
    routerBusy.value = false;
  }
}

async function resetStageRoute() {
  stageChain.value = [];
  if (selectedStage.value?.isPreReview) preReviewExecutor.value = 'cli';
  await saveStageRoute();
}

function openProjectConfig(isAdding: boolean) {
  const id = isAdding ? available.value[0]?.id : project.value?.id;
  if (!id) return;
  configAdding.value = isAdding;
  configProjectId.value = id;
  configOpen.value = true;
}

async function saveProjectConfig(id: string, config: FactoryProjectConfig) {
  const ok = await configureProject(id, config);
  if (ok) {
    configOpen.value = false;
    selectedProject.value = id;
  }
}

function openRouterSettings() {
  expanded.value = false;
  openSettings('router');
}
</script>

<template>
  <Teleport to="body" :disabled="!expanded">
    <section class="monitor" :class="{ expanded }" data-testid="factory-monitor" @keydown.esc="selectedStageId ? (selectedStageId = null) : (expanded = false)">
      <header>
        <VSelect v-if="installed.length" :model-value="project?.id" :options="installed" option-label="name" option-value="id" :aria-label="t('factory.preview.projects')" data-testid="factory-monitor-project" @update:model-value="selectedProject = $event" />
        <template v-if="entry && project">
          <VToggleSwitch :model-value="project.enabled" :disabled="busy || (!!project.problem && !project.enabled)" :aria-label="t('factory.control.switch', { name: project.name })" data-testid="factory-monitor-intake" @update:model-value="toggle(project.id, $event)" />
          <VTag :severity="project.enabled ? 'success' : 'secondary'" :value="t(project.enabled ? 'factory.control.open' : 'factory.control.closed')" />
          <span>{{ [project.workspace, entry.source.tracker, project.label, entry.source.revision.slice(0, 8)].filter(Boolean).join(' · ') }}</span>
          <VButton size="small" severity="secondary" :label="t('factory.control.configure')" :disabled="busy" data-testid="factory-monitor-configure" @click="openProjectConfig(false)" />
          <template v-if="hasLite">
            <span>{{ t('factory.control.path') }}</span>
            <VButton size="small" :severity="lite ? 'primary' : 'secondary'" :aria-pressed="lite" label="Lite" data-testid="factory-path-lite" @click="lite = true" />
            <VButton size="small" :severity="lite ? 'secondary' : 'primary'" :aria-pressed="!lite" label="Full" data-testid="factory-path-full" @click="lite = false" />
          </template>
        </template>
        <VButton v-else-if="available.length" size="small" :label="t('factory.control.addProject')" :disabled="busy" data-testid="factory-monitor-add" @click="openProjectConfig(true)" />
        <span class="spacer" />
        <VButton size="small" text :label="t('rules.fit')" @click="fit" />
        <VButton size="small" text :label="t('factory.refresh')" @click="reload" />
        <VButton size="small" severity="secondary" :label="t(expanded ? 'factory.preview.collapse' : 'factory.preview.expand')" data-testid="factory-monitor-expand" @click="expanded = !expanded" />
      </header>
      <p v-if="error || !entry || !roles.length" class="empty-msg">{{ error || t(entry ? 'factory.control.noRoles' : 'factory.control.missing') }}</p>
      <template v-else>
        <VMessage v-if="project?.problem" severity="warn" class="banner">{{ project.problem }}</VMessage>
        <div class="workspace">
          <div class="board">
            <VueFlow :id="flowId" :nodes="graph.nodes" :edges="graph.edges" fit-view-on-init :min-zoom=".1" :nodes-draggable="false" :nodes-connectable="false" :delete-key-code="null" @nodes-initialized="fit" @pane-click="selectedStageId = null" @node-click="selectedStageId = $event.node.id">
              <template #node-stage="{ id, data }">
                <div class="stage" :class="{ active: data.items.length, waiting: data.waiting, selected: data.selected }" :data-testid="'factory-stage-' + id">
                  <Handle type="target" id="in" :position="data.reverse ? Position.Right : Position.Left" />
                  <Handle type="target" id="back" :position="Position.Bottom" />
                  <strong>{{ data.number }} · {{ id.replaceAll('_', ' ') }}</strong>
                  <small>{{ data.role || t('factory.control.humanStage') }}</small>
                  <span v-if="data.route" class="route-pill" :class="{ custom: data.route.source === 'stage' || data.route.source === 'external' }">{{ data.route.label }}</span>
                  <div v-if="data.items.length" class="node-items">
                    <VButton v-for="item in data.items.slice(0, 2)" :key="item.key" text size="small" :label="item.key" @click.stop="openChannelFor(item.key)" />
                  </div>
                  <Handle type="source" id="out" :position="data.reverse ? Position.Left : Position.Right" />
                  <Handle type="source" id="return" :position="Position.Bottom" />
                </div>
              </template>
            </VueFlow>
          </div>
          <aside v-if="selectedStage" class="inspector" data-testid="factory-stage-inspector">
            <VButton class="close" text severity="secondary" label="×" :aria-label="t('common.close')" data-testid="factory-inspector-close" @click="selectedStageId = null" />
            <h3>{{ selectedStage.title }}</h3>
            <small v-if="selectedStage.role" class="mono">{{ selectedStage.role }}</small>
            <p v-else class="muted">{{ t('factory.control.humanStageHint') }}</p>

            <template v-if="selectedStage.role">
              <div v-if="selectedStage.route" class="current-route">
                <span>{{ t('factory.control.effectiveRoute') }}</span>
                <strong>{{ selectedStage.route.label }}</strong>
                <small>{{ selectedStage.route.source === 'blueprint' ? t('factory.preview.blueprint') : t(`factory.control.routeSource_${selectedStage.route.source}`) }}</small>
              </div>

              <label v-if="selectedStage.isPreReview" class="vr-form-field">
                <span>{{ t('factory.preview.reviewer') }}</span>
                <VSelect v-model="preReviewExecutor" :options="reviewerOptions" option-label="label" option-value="value" data-testid="factory-stage-executor" />
              </label>

              <template v-if="!selectedStage.isPreReview || preReviewExecutor === 'cli'">
                <div class="chain-head">
                  <span>{{ t('factory.control.stageChain') }}</span>
                  <VButton size="small" text :label="t('factory.control.addTarget')" data-testid="factory-stage-add-target" @click="stageChain.push(newTarget())">
                    <template #icon><Plus :size="14" /></template>
                  </VButton>
                </div>
                <p v-if="!stageChain.length" class="muted">{{ t('factory.control.stageInherits') }}</p>
                <div v-for="(target, index) in stageChain" :key="index" class="target-card" :data-testid="'factory-stage-target-' + index">
                  <div class="target-top">
                    <span class="muted">#{{ index + 1 }}</span>
                    <VSelect :model-value="target.kind" :options="kindOptions" option-label="label" option-value="value" :aria-label="t('factory.preview.agent')" @update:model-value="stageChain[index] = newTarget($event)" />
                    <VIconButton :disabled="index === 0" :label="t('router.moveUp')" @click="moveTarget(index, -1)">
                      <template #icon><ArrowUp :size="14" /></template>
                    </VIconButton>
                    <VIconButton :disabled="index === stageChain.length - 1" :label="t('router.moveDown')" @click="moveTarget(index, 1)">
                      <template #icon><ArrowDown :size="14" /></template>
                    </VIconButton>
                    <VIconButton :label="t('router.remove')" @click="stageChain.splice(index, 1)">
                      <template #icon><Trash2 :size="14" /></template>
                    </VIconButton>
                  </div>
                  <LaunchModelEffortPicker :harness="target.kind" :model="target.model" :effort="target.effort" trigger-testid="factory-stage-pair" @change="Object.assign(target, $event)" />
                </div>
              </template>

              <VMessage v-if="routerError" severity="error">{{ routerError }}</VMessage>
              <VMessage v-if="routerSaved" severity="success">{{ t('factory.control.stageSaved') }}</VMessage>
              <div class="inspector-actions">
                <VButton size="small" :label="t('common.save')" :loading="routerBusy" data-testid="factory-stage-save" @click="saveStageRoute" />
                <VButton v-if="stageChain.length || (selectedStage.isPreReview && preReviewExecutor !== 'cli')" size="small" text severity="secondary" :label="t('factory.control.resetStage')" :disabled="routerBusy" data-testid="factory-stage-reset" @click="resetStageRoute" />
              </div>
              <VButton text severity="secondary" size="small" :label="t('factory.preview.quotaInRouter')" data-testid="factory-stage-open-router" @click="openRouterSettings" />
            </template>

            <div v-if="selectedStage.items.length" class="stage-items">
              <h4>{{ t('factory.control.items') }} · {{ selectedStage.items.length }}</h4>
              <VButton v-for="item in selectedStage.items" :key="item.key" text size="small" :label="item.key" @click="openChannelFor(item.key)" />
            </div>
          </aside>
        </div>
        <footer>
          <span>{{ t('factory.control.items') }} · {{ items.length }}</span>
          <span class="hint-foot">{{ t('factory.control.clickStageHint') }}</span>
          <VButton v-for="item in items" :key="item.key" text size="small" :label="item.key + ' · ' + item.state" @click="openChannelFor(item.key)" />
        </footer>
      </template>

      <FactoryProjectDialog
        v-model:visible="configOpen"
        v-model:project-id="configProjectId"
        :adding="configAdding"
        :rows="rows"
        :available-rows="available"
        :blueprints="blueprints"
        :busy="busy"
        :error="error"
        @save="saveProjectConfig"
      />
    </section>
  </Teleport>
</template>

<style scoped>
.monitor { display: flex; flex-direction: column; min-height: 0; flex: 1; background: var(--vr-color-canvas); color: var(--vr-color-text); font-size: var(--vr-font-size-sm); }
.expanded { position: fixed; inset: 0; z-index: var(--vr-z-panel); }
header, footer { display: flex; align-items: center; flex-wrap: wrap; gap: var(--vr-space-3); padding: var(--vr-space-3); background: var(--vr-color-surface); border-bottom: 1px solid var(--vr-color-border); }
footer { border-bottom: 0; border-top: 1px solid var(--vr-color-border); max-height: 20%; overflow: auto; }
.spacer { flex: 1; }
.empty-msg { padding: var(--vr-space-4); color: var(--vr-color-text-muted); }
.banner { margin: var(--vr-space-2) var(--vr-space-3) 0; }
.workspace { display: flex; flex: 1; min-height: 0; overflow: hidden; }
.board { flex: 1; min-width: 0; min-height: 0; background: radial-gradient(var(--vr-color-border) 1px, transparent 1px) 0 0 / 18px 18px; }
.stage { display: grid; gap: var(--vr-space-1); width: 255px; min-height: 92px; align-content: center; padding: var(--vr-space-3); background: var(--vr-color-surface); border: 1px solid var(--vr-color-border); border-radius: var(--vr-radius-md); overflow-wrap: anywhere; cursor: pointer; }
.stage.selected { border-color: var(--vr-status-running); box-shadow: inset 4px 0 var(--vr-status-running); }
.stage.active { border-color: var(--vr-status-live); box-shadow: inset 4px 0 var(--vr-status-live); }
.stage.waiting { border-color: var(--vr-status-feedback); box-shadow: inset 4px 0 var(--vr-status-feedback); }
.route-pill { font-family: var(--vr-font-mono); font-size: var(--vr-font-size-xs); color: var(--vr-color-text-muted); }
.route-pill.custom { color: var(--vr-status-running); }
.node-items { display: flex; flex-wrap: wrap; gap: var(--vr-space-1); }
.inspector { position: relative; flex: 0 0 min(320px, 44%); box-sizing: border-box; overflow: auto; border-left: 1px solid var(--vr-color-border); background: var(--vr-color-surface); padding: var(--vr-space-4); display: flex; flex-direction: column; gap: var(--vr-space-3); }
.inspector h3 { margin: 0; padding-right: var(--vr-space-6); text-transform: capitalize; }
.inspector h4 { margin: 0; font-size: var(--vr-font-size-xs); color: var(--vr-color-text-muted); text-transform: uppercase; }
.close { position: absolute; right: var(--vr-space-2); top: var(--vr-space-2); }
.mono { font-family: var(--vr-font-mono); font-size: var(--vr-font-size-xs); }
.muted, .hint-foot { color: var(--vr-color-text-muted); font-size: var(--vr-font-size-xs); margin: 0; }
.current-route { display: grid; gap: var(--vr-space-1); padding: var(--vr-space-2) var(--vr-space-3); border: 1px solid var(--vr-color-border); border-radius: var(--vr-radius-sm); background: var(--vr-color-canvas); }
.current-route > span { font-size: var(--vr-font-size-xs); color: var(--vr-color-text-muted); }
.current-route > strong { font-family: var(--vr-font-mono); font-size: var(--vr-font-size-xs); }
.chain-head { display: flex; align-items: center; justify-content: space-between; gap: var(--vr-space-2); font-size: var(--vr-font-size-xs); color: var(--vr-color-text-muted); }
.target-card { display: flex; flex-direction: column; gap: var(--vr-space-2); padding: var(--vr-space-2); border: 1px solid var(--vr-color-border); border-radius: var(--vr-radius-sm); background: var(--vr-color-canvas); }
.target-top { display: flex; align-items: center; gap: var(--vr-space-1); }
.target-top > :nth-child(2) { flex: 1; min-width: 0; }
.inspector-actions { display: flex; flex-wrap: wrap; align-items: center; gap: var(--vr-space-2); }
.stage-items { display: flex; flex-direction: column; align-items: flex-start; gap: var(--vr-space-1); padding-top: var(--vr-space-2); border-top: 1px solid var(--vr-color-border); }
small, span { color: var(--vr-color-text-muted); }
.board :deep(.vue-flow__handle) { background: var(--vr-color-text-muted); }
</style>
