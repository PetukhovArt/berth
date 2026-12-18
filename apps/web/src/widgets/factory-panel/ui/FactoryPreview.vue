<script setup lang="ts">
import '@vue-flow/core/dist/style.css';
import { computed, nextTick, ref, useId, watch } from 'vue';
import { Handle, MarkerType, Position, useVueFlow, VueFlow } from '@vue-flow/core';
import { useBerth } from '../../../entities/session';
import { openFactory } from '../../../entities/factory';
import { leaveSettings, openSettings } from '../../../shared/model/nav';
import { t } from '../../../shared/lib/i18n/i18n';
import { VButton, VSelect, VTag, VToggleSwitch } from '../../../shared/ui/kit';
import { acceptReport, copy, defaults, factoryMode, interrupt, manualRework, model, previewActive, previewProject, publish, retry, selectedProject, start, steps, type Failure, type Step } from '../model/preview';

type Page = 'settings' | 'graph' | 'work';
const props = defineProps<{ page?: Page }>();
const localPage = ref<Page>('settings');
const page = computed(() => props.page === 'graph' ? factoryMode.value : props.page ?? localPage.value);
const expanded = ref(false);
const details = ref(false);
const flowId = useId();
const { fitView, zoomIn, zoomOut, viewport } = useVueFlow(flowId);

function fit() {
  void fitView({ padding: 0.16, maxZoom: 1.8 });
}
function scheduleFit() {
  void nextTick(() => requestAnimationFrame(() => requestAnimationFrame(fit)));
}
function toggleSize() {
  expanded.value = !expanded.value;
  scheduleFit();
}
watch([page, selectedProject], scheduleFit, { immediate: true });
function closeOverlay() {
  if (details.value) details.value = false;
  else if (expanded.value) toggleSize();
}
const berth = useBerth();
const registered = computed(() => Array.from(berth?.entities.value.projects.values() ?? [], ({ id, name }) => ({ id, name })));
const projects = computed(() => {
  const list = registered.value.length ? registered.value : [{ id: 'demo-frontend', name: 'frontend' }, { id: 'demo-berth', name: 'berth' }];
  return list.map(item => ({ ...item, config: previewProject(item.id) }));
});
watch(projects, list => {
  if (list[0] && !list.some(p => p.id === selectedProject.value)) selectedProject.value = list[0].id;
}, { immediate: true });
const project = computed(() => previewProject(selectedProject.value));
const run = computed(() => project.value.run);
const last = computed(() => run.value?.history.at(-1));
const expired = computed(() => run.value?.history.find(a => a.status !== 'running' && a.status !== 'accepted'));
const draft = computed(() => project.value.draft);
const showingRun = computed(() => page.value === 'work' && !!run.value);
const flow = computed(() => showingRun.value ? run.value!.flow : page.value === 'graph' ? draft.value : project.value.live);
const order = computed(() => steps(flow.value));
const step = ref<Step>('plan');
const edit = computed(() => draft.value.assignments[step.value]);
const locked = computed(() => ['plan', 'review', 'cross'].includes(step.value));
const dirty = computed(() => JSON.stringify(draft.value) !== JSON.stringify(project.value.live));
const conflict = computed(() => draft.value.cross && draft.value.assignments.cross.agent === draft.value.assignments.implement.agent);
const changed = computed(() => JSON.stringify(edit.value) !== JSON.stringify(defaults().assignments[step.value]));
const pages: Page[] = ['graph', 'work'];
const problem = ref<Failure>('expired');
const destination = ref<'same' | 'remote' | 'cloud' | 'alternate'>('same');
const failures: Failure[] = ['expired', 'quota', 'invalid', 'timeout'];
const machines = ['local', 'remote', 'cloud'] as const;
const reviewers = ['session', 'external'] as const;
const external = computed(() => step.value === 'review' && draft.value.reviewer === 'external');
const fallback = ['wait', 'alternate'] as const;
const destinations = ['same', 'remote', 'cloud', 'alternate'] as const;
const summary = computed(() => run.value?.history.reduce((sum, item) => {
  const minutes = item.status === 'accepted' ? 4 : 1;
  return { minutes: sum.minutes + minutes, tokens: sum.tokens + minutes * 740 };
}, { minutes: 0, tokens: 0 }));
watch(order, ids => { if (!ids.includes(step.value)) step.value = 'plan'; });
watch([project, last], () => { destination.value = 'same'; problem.value = 'expired'; });

async function go(next: Page, id = selectedProject.value) {
  selectedProject.value = id;
  details.value = false;
  if (!props.page) {
    if (next === 'settings') expanded.value = false;
    localPage.value = next;
    return;
  }
  if (next === 'settings') {
    expanded.value = false;
    openSettings('factory');
    return;
  }
  previewActive.value = true;
  factoryMode.value = next;
  if (page.value === 'settings') {
    await leaveSettings();
    openFactory();
  }
}

function resetSimulation() {
  project.value.run = undefined;
  project.value.duplicate = false;
  project.value.merged = false;
  details.value = false;
}

function simulate() {
  start(project.value);
  details.value = true;
}

function toggleReview() {
  details.value = true;
  draft.value.cross = !draft.value.cross;
  draft.value.positions = {};
  step.value = draft.value.cross ? 'cross' : 'review';
}

function choose(id: string) {
  const found = order.value.find(item => item === id);
  if (found) step.value = found;
  details.value = !!found || showingRun.value;
}

function moved(node: { id: string; position: { x: number; y: number } }) {
  if (page.value === 'graph') draft.value.positions[node.id] = { ...node.position };
}

const nodes = computed(() => [...order.value, 'human' as const].map((id, i) => {
  const reverse = Math.floor(i / 3) % 2 === 1;
  const assignment = id === 'human' ? null : flow.value.assignments[id];
  const attempt = showingRun.value ? run.value?.history.findLast(a => a.step === id) : undefined;
  const route = attempt ?? assignment;
  const delegated = id === 'review' && flow.value.reviewer === 'external';
  return {
    id, type: 'role',
    position: flow.value.positions[id] ?? { x: (reverse ? 2 - i % 3 : i % 3) * 380, y: Math.floor(i / 3) * 220 },
    data: {
      title: t(`factory.preview.${id}`),
      details: delegated ? 'MCP · reviewer-a' : route ? route.agent + ' · ' + model(route) + ' / ' + route.effort : t('factory.preview.decision'),
      location: delegated ? 'review.requested' : route ? t(`factory.preview.${route.machine}`) : '',
      state: attempt?.status, picked: details.value && page.value === 'graph' && id === step.value,
      source: i % 3 === 2 ? Position.Bottom : reverse ? Position.Left : Position.Right,
      target: i % 3 ? reverse ? Position.Right : Position.Left : Position.Top,
    },
  };
}));
const edges = computed(() => {
  const links = nodes.value.flatMap((source, i) => {
    const target = nodes.value[i + 1];
    return target ? [{ id: source.id + '-' + target.id, source: source.id, target: target.id, markerEnd: MarkerType.ArrowClosed, type: 'straight' }] : [];
  });
  return [...links, { id: 'rework', source: 'review', sourceHandle: 'issues', target: flow.value.target, targetHandle: 'back', type: 'smoothstep',
    label: '↩ ×' + flow.value.returns, labelStyle: { fill: 'var(--vr-status-feedback)' }, labelBgStyle: { fill: 'var(--vr-color-canvas)' },
    style: { stroke: 'var(--vr-status-feedback)', strokeDasharray: '5 4' }, markerEnd: MarkerType.ArrowClosed }];
});
</script>

<template>
  <Teleport to="body" :disabled="!expanded">
  <section class="preview" tabindex="-1" data-testid="factory-preview" :class="{ expanded, canvas: page !== 'settings' }" :data-page="page" @keydown.esc="closeOverlay">
    <template v-if="page === 'settings'">
      <h2>{{ t('factory.title') }}</h2>
      <small>{{ t('factory.preview.intro') }}</small>
      <p>{{ t('factory.preview.policy') }}</p>
      <h3>{{ registered.length ? t('factory.preview.projects') : t('factory.preview.sample') }}</h3>
      <div v-for="item in projects" :key="item.id" class="project">
        <VToggleSwitch v-model="item.config.enabled" :input-id="'intake-' + item.id" :aria-label="item.name" :data-testid="'preview-toggle-' + item.id" />
        <div class="grow"><strong>{{ item.name }}</strong><small>{{ t(item.config.enabled ? 'factory.preview.on' : 'factory.preview.off') }} · Jig / {{ item.config.live.profile }} · v{{ item.config.version }}</small></div>
        <label>{{ t('factory.preview.rule') }}<VSelect v-model="item.config.trigger" :options="['factory-inbox', 'factory-pilot']" :data-testid="'preview-trigger-' + item.id" /></label>
        <VButton severity="secondary" :label="t('factory.preview.blueprint')" :data-testid="'preview-edit-' + item.id" @click="go('graph', item.id)" />
      </div>
    </template>
    <template v-else>
      <nav>
        <VTag severity="secondary" :value="t('factory.preview.demo')" />
        <VSelect v-model="selectedProject" :options="projects" option-label="name" option-value="id" :aria-label="t('factory.preview.projects')" data-testid="preview-project" />
        <VButton v-for="name in pages" :key="name" :label="t(`factory.preview.${name}`)" severity="secondary" :aria-pressed="name === page" :data-testid="'preview-' + name" @click="go(name)" />
        <strong>v{{ showingRun ? run?.version : project.version }}</strong>
        <VTag :severity="project.enabled ? 'success' : 'secondary'" :value="t(project.enabled ? 'factory.preview.ready' : 'factory.preview.disabled')" />
        <template v-if="page === 'graph'">
          <VSelect v-model="draft.profile" :options="['Lite','Full']" :aria-label="t('factory.preview.profile')" data-testid="preview-profile" @change="draft.positions = {}" />
          <VButton size="small" severity="secondary" :label="t('factory.preview.revert')" :disabled="!dirty" @click="project.draft = copy(project.live)" />
          <VButton size="small" :label="t('factory.preview.publish', { n: project.version + 1 })" :disabled="!dirty || conflict" data-testid="preview-publish" @click="publish(project)" />
        </template>
        <span class="grow" />
        <VButton text severity="secondary" size="small" :label="t('factory.preview.settings')" data-testid="preview-settings" @click="go('settings')" />
        <VButton v-if="props.page && !expanded" text severity="secondary" size="small" :label="t('factory.preview.exit')" data-testid="preview-exit" @click="previewActive = false" />
      </nav>
      <div class="studio">
        <div class="board">
          <div v-if="page === 'work'" class="tools">
            <span>{{ flow.profile }} · {{ run?.trigger ?? project.trigger }}</span>
            <VButton v-if="!run" :label="t('factory.preview.start')" :disabled="!project.enabled" data-testid="preview-start" @click="simulate" />
            <template v-else>
              <VButton :label="t('factory.preview.details')" data-testid="preview-details" @click="details = !details" />
              <VButton severity="secondary" :label="t('factory.preview.resetDemo')" data-testid="preview-reset" @click="resetSimulation" />
            </template>
          </div>
          <div class="tools" v-else>
            <VButton severity="secondary" size="small" :label="t(draft.cross ? 'factory.preview.remove' : 'factory.preview.add')" data-testid="preview-cross" @click="toggleReview" />
            <VButton text severity="secondary" size="small" :label="t('factory.preview.layout')" @click="draft.positions = {}; scheduleFit()" />
          </div>
          <div class="zoom">
            <VButton severity="secondary" label="−" :aria-label="t('rules.zoomOut')" data-testid="preview-minus" @click="zoomOut()" />
            <span>{{ Math.round(viewport.zoom * 100) }}%</span>
            <VButton severity="secondary" label="+" :aria-label="t('rules.zoomIn')" data-testid="preview-plus" @click="zoomIn()" />
            <VButton severity="secondary" :label="t('rules.fit')" data-testid="preview-fit" @click="fit" />
            <VButton severity="secondary" :label="t(expanded ? 'factory.preview.collapse' : 'factory.preview.expand')" data-testid="preview-expand" @click="toggleSize" />
          </div>
          <VueFlow :id="flowId" @pane-click="details = false" :key="selectedProject + order.join() + page" class="graph" :nodes="nodes" :edges="edges" fit-view-on-init @nodes-initialized="scheduleFit" :nodes-connectable="false" :nodes-draggable="page === 'graph'" :max-zoom="3" :min-zoom=".25" @node-click="choose($event.node.id)" @node-drag-stop="moved($event.node)">
            <template #node-role="{ id, data }">
              <div class="node" :class="{ picked: data.picked }" :data-state="data.state" :data-testid="'preview-node-' + id">
                <Handle type="target" :position="data.target" />
                <Handle v-if="id === flow.target" id="back" type="target" :position="flow.profile === 'Lite' ? Position.Top : Position.Bottom" />
                <strong>{{ data.title }}</strong>
                <span>{{ data.details }}</span>
                <small>{{ data.state ? t(`factory.preview.${data.state}` as 'factory.preview.running') : data.location }}</small>
                <Handle v-if="id !== 'human'" type="source" :position="data.source" />
                <Handle v-if="id === 'review'" id="issues" type="source" :position="flow.profile === 'Lite' ? Position.Top : Position.Bottom" />
              </div>
            </template>
          </VueFlow>
        </div>
        <aside v-if="details && page === 'graph'">
          <VButton class="close" text severity="secondary" label="×" :aria-label="t('common.close')" data-testid="preview-close" @click="details = false" />
          <h3>{{ t(`factory.preview.${step}`) }}</h3>
          <label v-if="step === 'review'">{{ t('factory.preview.reviewer') }}
            <VSelect v-model="draft.reviewer" :options="reviewers.map(id => ({ id, name:t(`factory.preview.${id}`) }))" option-label="name" option-value="id" data-testid="preview-reviewer" />
          </label>
          <template v-if="external">
            <strong>reviewer-a · Ed25519</strong>
            <p>{{ t('factory.preview.binding') }}</p>
            <small>{{ t('factory.preview.transport') }}</small>
          </template>
          <template v-else>
          <small>{{ t(changed ? 'factory.preview.override' : 'factory.preview.defaultRoute') }} · {{ model(edit) }}</small>
          <div class="fields">
            <label>{{ t('factory.preview.agent') }}<VSelect v-model="edit.agent" :options="['Codex','Claude']" data-testid="preview-agent" /></label>
            <label>{{ t('factory.preview.tier') }}<VSelect v-model="edit.tier" :disabled="step === 'plan'" :options="['Pro','Balanced']" data-testid="preview-tier" /></label>
            <label>Effort<VSelect v-model="edit.effort" :disabled="locked" :options="['medium','high']" data-testid="preview-effort" /></label>
            <label>{{ t('factory.preview.account') }}<VSelect v-model="edit.account" :options="['A','B']" data-testid="preview-account" /></label>
          </div>
          <label>{{ t('factory.preview.machine') }}<VSelect v-model="edit.machine" :options="machines.map(id => ({ id, name:t(`factory.preview.${id}`) }))" option-label="name" option-value="id" data-testid="preview-machine" /></label>
          <label>{{ t('factory.preview.fallback') }}<VSelect v-model="edit.fallback" :options="fallback.map(id => ({ id, name:t(`factory.preview.${id}`) }))" option-label="name" option-value="id" data-testid="preview-fallback" /></label>
          <small v-if="locked">{{ t('factory.preview.locked') }}</small>
          <small v-if="step === 'cross' || step === 'review'">{{ t(step === 'cross' ? 'factory.preview.independent' : 'factory.preview.fresh') }}</small>
          <VButton v-if="changed" text severity="secondary" :label="t('factory.preview.inherit')" @click="draft.assignments[step] = defaults().assignments[step]" />
          </template>
          <template v-if="step === 'review' || step === 'cross'">
            <label>{{ t('factory.preview.target') }}<VSelect v-model="draft.target" :options="[{id:'implement',name:t('factory.preview.implement')},{id:'plan',name:t('factory.preview.plan')}]" option-label="name" option-value="id" data-testid="preview-target" /></label>
            <label>{{ t('factory.preview.returns') }}<VSelect v-model="draft.returns" :options="[1,2,3]" data-testid="preview-rounds" /></label>
          </template>
          <p role="status" :class="{warning:conflict}">{{ conflict ? t('factory.preview.routeMismatch') : t(dirty ? 'factory.preview.draft' : 'factory.preview.clean') }}</p>
        </aside>
        <aside v-else-if="details && showingRun && run && last">
          <VButton class="close" text severity="secondary" label="×" :aria-label="t('common.close')" data-testid="preview-close" @click="details = false" />
          <h3>{{ run.done ? t('factory.preview.human') : t(`factory.preview.${last.step}`) + ' · #' + last.number }}</h3>
          <template v-if="last.receipt">
            <strong>reviewer-a · {{ last.receipt }}</strong>
            <small>base 5db117e → HEAD {{ last.sha }}</small>
            <small>{{ t('factory.preview.transport') }}</small>
          </template>
          <small v-else>{{ last.agent }} · {{ model(last) }} / {{ last.effort }} · {{ last.account }}<br>{{ t(`factory.preview.${last.machine}`) }} · {{ last.sha }}</small>
          <template v-if="run.done">
            <p>{{ t(project.merged ? 'factory.preview.merged' : 'factory.preview.done') }}</p>
            <VButton v-if="!project.merged" :label="t('factory.preview.confirm')" data-testid="preview-merge" @click="project.merged = true" />
          </template>
          <template v-else-if="last.status === 'running'">
            <VButton :label="last.receipt ? t(`factory.preview.${last.receipt}`) : t('factory.preview.accept')" data-testid="preview-accept" @click="acceptReport(run, last)" />
            <VButton v-if="['review','cross'].includes(last.step) && (!last.receipt || last.receipt === 'claimed')" severity="secondary" :label="t('factory.preview.changes')" data-testid="preview-changes" @click="interrupt(run, 'changes')" />
            <VButton severity="secondary" :label="t('factory.preview.pause')" data-testid="preview-pause" @click="interrupt(run,'paused')" />
            <label>{{ t('factory.preview.simulate') }}<VSelect v-model="problem" :options="failures.map(id => ({id, name:t(`factory.preview.${id}`)}))" option-label="name" option-value="id" data-testid="preview-failure" /></label>
            <VButton severity="secondary" :label="t('factory.preview.simulate')" data-testid="preview-expire" @click="interrupt(run,problem)" />
          </template>
          <template v-else-if="last.status === 'changes'">
            <p>{{ t('factory.preview.limit') }}</p>
            <VButton :label="t('factory.preview.promote')" data-testid="preview-manual" @click="manualRework(run)" />
          </template>
          <template v-else>
            <p class="warning">{{ t('factory.preview.reason') }} · {{ t(`factory.preview.${last.status}`) }}</p>
            <label v-if="!last.receipt">{{ t('factory.preview.assign') }}<VSelect v-model="destination" :options="destinations.map(id => ({id, name:t(`factory.preview.${id}`)}))" option-label="name" option-value="id" data-testid="preview-destination" /></label>
            <VButton :label="t(last.receipt ? 'factory.preview.retrySame' : 'factory.preview.retry')" data-testid="preview-retry" @click="retry(run,last.receipt ? 'same' : destination)" />
          </template>
          <VButton v-if="expired && !run.done" text severity="secondary" :label="t('factory.preview.late')" data-testid="preview-late" @click="acceptReport(run,expired)" />
          <small v-if="run.stale" role="status">{{ t('factory.preview.ignored') }}</small>
          <strong v-if="summary">{{ summary.minutes }} {{ t('factory.preview.minutes') }} · {{ summary.tokens }} {{ t('factory.preview.fee') }}</strong>
          <small>ticket.taken · {{ run.trigger }} → {{ run.flow.profile }} / v{{ run.version }}</small>
          <VButton text severity="secondary" :disabled="!project.enabled" :label="t('factory.preview.repeat')" data-testid="preview-repeat" @click="simulate" />
          <small v-if="project.duplicate">{{ t('factory.preview.duplicate') }}</small>
        <h3>{{ t('factory.preview.history') }}</h3>
        <div v-for="a in run.history" :key="a.step + a.number" class="attempt">
          <strong>{{ t(`factory.preview.${a.step}`) }} #{{ a.number }}</strong>
          <span v-if="a.receipt">MCP · reviewer-a · {{ a.receipt === 'verified' ? t('factory.preview.verified') : a.receipt }} · {{ a.sha }}</span>
          <template v-else>
            <span>{{ a.agent }} · {{ model(a) }} / {{ a.effort }} · {{ a.account }}</span>
            <small>{{ t(`factory.preview.${a.machine}`) }} · {{ a.sha }}</small>
          </template>
          <span>{{ t(`factory.preview.${a.status}`) }}</span>
          <small v-if="a.status === 'accepted'">{{ t(`factory.preview.${a.step}Out`) }}</small>
        </div>
        </aside>
      </div>
    </template>
  </section>
  </Teleport>
</template>

<style scoped>
.preview {
  box-sizing: border-box;
  width: 100%;
  height: 100%;
  padding: clamp(12px, 2vw, 26px);
  overflow: auto;
  container-type: inline-size;
  background: var(--vr-color-canvas);
  color: var(--vr-color-text);
  font-size: var(--vr-font-size-sm);
}
.preview[data-page="settings"] { height: auto; }
 .project, nav, .attempt { display: flex; align-items: center; flex-wrap: wrap; gap: 12px; }
.grow { flex: 1; min-width: 0; text-align: left; }
nav { border-bottom: 1px solid var(--vr-color-border); margin-bottom: 16px; padding-bottom: 10px; }
nav [aria-pressed=true] { color: var(--vr-status-running); background: var(--vr-color-surface-muted); }
h2, h3 { margin: 0 0 6px; font-size: 1.3em; }
h3 { font-size: 1.1em; margin: 14px 0; }
small, p { display: block; color: var(--vr-color-text-muted); line-height: 1.45; }
small { font-size: var(--vr-font-size-xs); }
.project, .attempt { padding: 14px 0; border-top: 1px solid var(--vr-color-border); }
.project strong { display: block; margin-bottom: 5px; }
.preview.canvas { display: flex; flex-direction: column; padding: 0; overflow: hidden; min-height: 0; }
.preview.expanded { position: fixed; inset: 0; z-index: 900; }
.preview nav { flex: none; padding: 8px 12px; margin: 0; gap: 7px; background: var(--vr-color-surface); border-bottom: 1px solid var(--vr-color-border); }
.preview nav > strong { flex: none; }
.studio { position: relative; flex: 1; min-height: 0; overflow: hidden; }
.board { position: absolute; inset: 0; background: radial-gradient(var(--vr-color-border) 1px, transparent 1px) 0 0 / 18px 18px; }
.graph { width: 100%; height: 100%; }
.tools, .zoom { position: absolute; left: 12px; display: flex; align-items: center; gap: 6px; flex-wrap: wrap; z-index: 5; padding: 4px; background: var(--vr-color-surface); border: 1px solid var(--vr-color-border); border-radius: 9px; }
.tools { top: 12px; }
.zoom { bottom: 12px; }
.zoom span { min-width: 4em; text-align: center; font-variant-numeric: tabular-nums; }
.close { position: absolute; right: 8px; top: 8px; }
.node { width: 280px; min-height: 122px; box-sizing: border-box; border: 1px solid var(--vr-color-border); background: var(--vr-color-surface); border-radius: 9px; display: grid; gap: 6px; padding: 12px; }
.node strong { font-size: 1.06em; }
.node span { font-family: var(--vr-font-mono); font-size: var(--vr-font-size-xs); }
.node.picked, .node[data-state=running] { border-color: var(--vr-status-running); box-shadow: inset 3px 0 var(--vr-status-running); }
.node[data-state=accepted] { border-color: var(--vr-status-live); }
.node[data-state]:not([data-state=running],[data-state=accepted]) { border-color: var(--vr-status-feedback); }
.graph :deep(.vue-flow__edge-path) { stroke: var(--vr-color-text-muted); }
.graph :deep(.vue-flow__handle) { background: var(--vr-color-text-muted); border: none; }
aside { position: absolute; top: 12px; bottom: 12px; right: 12px; width: min(295px, calc(100% - 24px)); box-sizing: border-box; z-index: 6; overflow: auto; border: 1px solid var(--vr-color-border); border-radius: 10px; display: flex; flex-direction: column; gap: 12px; background: var(--vr-color-surface); padding: 15px; border-left: 1px solid var(--vr-color-border); }
aside h3 { margin: 0; padding-right: 32px; }
aside > * { flex-shrink: 0; }
.fields { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; }
label { display: grid; gap: 4px; min-width: 0; color: var(--vr-color-text-muted); }
.warning { color: var(--vr-status-feedback); }
@container (max-width: 690px) {
  .project .grow { min-width: 40%; }
}
</style>
