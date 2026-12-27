<script setup lang="ts">
import BlueprintEditor from './BlueprintEditor.vue';
import { computed, onMounted, onScopeDispose, ref, shallowRef, watch } from 'vue';
import { describeError, LaunchModelEffortPicker, onRuleRun } from '../../../entities/session';
import { loadRouter, newTarget, ROUTE_KINDS, saveRouter, setStageChain, type ChainEntry, type PreReviewExecutor, type RouterDraft } from '../../../features/edit-router';
import { openSettings } from '../../../shared/model/nav';
import { t } from '../../../shared/lib/i18n/i18n';
import { ArrowDown, ArrowUp, Plus, Trash2 } from '../../../shared/ui/icons';
import { VButton, VMessage, VSelect, VTag, VToggleSwitch, VIconButton } from '../../../shared/ui/kit';
import { openItemChannel } from '../model/item-channel';
import { selectedProject, useIntakes, type FactoryProjectConfig } from '../model/intake';
import type { Blueprint, Stage } from '../model/blueprint';
import type { FactoryItem } from '../model/factory';
import FactoryProjectDialog from './FactoryProjectDialog.vue';

const props = defineProps<{ items: FactoryItem[]; liveError: boolean }>();
const emit = defineEmits<{ refresh: [] }>();
const { rows, blueprints, busy, error, refresh, toggle, configureProject } = useIntakes();

const installed = computed(() => rows.value.filter(row => row.entry));
const available = computed(() => rows.value.filter(row => !row.inFactory));
const project = computed(() => installed.value.find(row => row.id === selectedProject.value) ?? installed.value[0]);
const entry = computed(() => project.value?.entry);
const snapshot = computed(() => blueprints.value.find(bp => bp.revision === entry.value?.source.revision)?.blueprint);
const blueprint = computed<Blueprint | undefined>(() => {
  if (snapshot.value) return snapshot.value;
  const follow = entry.value?.coordinator.follow_roles;
  if (!follow?.roles.length) return;
  const states = new Set(follow.states);
  const gates = new Set(follow.roles.flatMap(role => role.from_gates ?? []));
  const stages = follow.roles.map(({ state, role, exits }) => {
    states.add(state);
    for (const exit of exits ?? []) if (exit.to) states.add(exit.to);
    return { id: state, state, role, exits: exits ?? [], inputs: [], report: '' };
  });
  return {
    blueprint: 1, name: entry.value?.coordinator.project ?? '', session: 'single',
    states: [...states].map(id => ({
      id, description: '', kind: stages.some(stage => stage.state === id) ? 'work' : gates.has(id) || follow.states.includes(id) ? 'human' : 'end',
    })),
    stages, gates: [], events: [],
  };
});
const stateName = (id: string) => id.replace(/[^A-Za-z0-9]/gu, '_').toLowerCase();
const items = computed(() => {
  const tracker = entry.value?.source.tracker;
  if (!tracker) return [];
  return props.items.filter(item => item.key.startsWith(`${tracker}#`) || item.key.startsWith(`${tracker}-`));
});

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

function effectiveRouteFor(stageId: string, stage: Stage): { label: string; source: 'stage' | 'role' | 'router' | 'coordinator' | 'external' | 'blueprint' } {
  const roleName = stage.role;
  const agent = stage['x-berth']?.agent;
  const reviewers = stage['x-berth']?.reviewers;
  if (reviewers?.length && blueprint.value?.session === 'per-stage') {
    const labels = reviewers.map(r => [r.harness, r.model, r.effort].filter(Boolean).join(' · '));
    return { label: labels.join(' + ') + ' → Collector', source: 'blueprint' };
  }
  if (agent) return { label: [agent.harness, agent.model, agent.effort].filter(Boolean).join(' · '), source: 'blueprint' };
  const draft = routerDraft.value;
  if (blueprint.value?.session === 'single' && isPreReviewStage(stageId) && draft?.preReviewExecutor === 'external') {
    return { label: draft.externalReviewer.label || t('factory.preview.external'), source: 'external' };
  }
  const direct = draft?.stages[stageId];
  if (direct?.[0]) return { label: formatEntry(direct[0]), source: 'stage' };
  const byRole = roleName ? draft?.roles[roleName] : undefined;
  if (byRole?.[0]) return { label: formatEntry(byRole[0]), source: 'role' };
  if (draft?.fallback[0]) return { label: formatEntry(draft.fallback[0]), source: 'router' };
  const coord = entry.value?.coordinator;
  const fallbackLabel = [coord?.harness, coord?.model, coord?.effort].filter(Boolean).join(' · ');
  return { label: fallbackLabel || t('factory.control.routerDefault'), source: 'coordinator' };
}

function syncStageEditor() {
  const id = selectedStage.value?.id;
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


watch(() => project.value?.id, () => { selectedStageId.value = null; });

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

const selectedStage = computed(() => {
  const stage = blueprint.value?.stages.find(s => s.state === selectedStageId.value);
  if (!stage) return;
  const id = stateName(stage.id);
  return { id, role: stage.role, route: effectiveRouteFor(id, stage), isPreReview: blueprint.value?.session === 'single' && isPreReviewStage(id) };
});
watch(selectedStage, syncStageEditor);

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
        </template>
        <VButton v-else-if="available.length" size="small" :label="t('factory.control.addProject')" :disabled="busy" data-testid="factory-monitor-add" @click="openProjectConfig(true)" />
        <span class="spacer" />
        <VButton size="small" text :label="t('factory.refresh')" @click="reload" />
        <VButton size="small" severity="secondary" :label="t(expanded ? 'factory.preview.collapse' : 'factory.preview.expand')" data-testid="factory-monitor-expand" @click="expanded = !expanded" />
      </header>
      <p v-if="error || !entry || !blueprint" class="empty-msg">{{ error || t(entry ? 'factory.control.noRoles' : 'factory.control.missing') }}</p>
      <template v-else-if="project">
        <VMessage v-if="project.problem" severity="warn" class="banner">{{ project.problem }}</VMessage>
        <BlueprintEditor :key="project.id" :blueprint="blueprint" :profile="project.profile" mode="live" :revision="entry?.source.revision" :items="items" :live-error="liveError" @select="selectedStageId = $event">
          <template #routes>
            <details v-if="selectedStage && snapshot" data-testid="factory-stage-inspector">
              <summary>{{ t('factory.flow.global') }}</summary>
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
            </details>
          </template>
        </BlueprintEditor>
        <footer>
          <span>{{ t('factory.control.items') }} · {{ items.length }}</span>
          <span class="hint-foot">{{ t('factory.control.clickStageHint') }}</span>
          <VButton v-for="item in items" :key="`${item.hub}/${item.key}`" text size="small" :label="item.key + ' · ' + item.state" @click="openItemChannel(item)" />
        </footer>
      </template>

      <FactoryProjectDialog v-if="configOpen"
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
summary { cursor: pointer; }
details > * { margin-block: var(--vr-space-2); }
.muted, .hint-foot { color: var(--vr-color-text-muted); font-size: var(--vr-font-size-xs); margin: 0; }
.current-route { display: grid; gap: var(--vr-space-1); padding: var(--vr-space-2) var(--vr-space-3); border: 1px solid var(--vr-color-border); border-radius: var(--vr-radius-sm); background: var(--vr-color-canvas); }
.current-route > span { font-size: var(--vr-font-size-xs); color: var(--vr-color-text-muted); }
.current-route > strong { font-family: var(--vr-font-mono); font-size: var(--vr-font-size-xs); }
.chain-head { display: flex; align-items: center; justify-content: space-between; gap: var(--vr-space-2); font-size: var(--vr-font-size-xs); color: var(--vr-color-text-muted); }
.target-card { display: flex; flex-direction: column; gap: var(--vr-space-2); padding: var(--vr-space-2); border: 1px solid var(--vr-color-border); border-radius: var(--vr-radius-sm); background: var(--vr-color-canvas); }
.target-top { display: flex; align-items: center; gap: var(--vr-space-1); }
.target-top > :nth-child(2) { flex: 1; min-width: 0; }
.inspector-actions { display: flex; flex-wrap: wrap; align-items: center; gap: var(--vr-space-2); }
small, span { color: var(--vr-color-text-muted); }
</style>
