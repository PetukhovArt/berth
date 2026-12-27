<script setup lang="ts">
import '@vue-flow/core/dist/style.css';
import { computed, nextTick, ref, shallowRef, useId, watch } from 'vue';
import { Handle, MarkerType, Position, useVueFlow, VueFlow, type Connection } from '@vue-flow/core';
import { t } from '../../../shared/lib/i18n/i18n';
import { Scan } from '../../../shared/ui/icons';
import { VButton, VInputText, VMessage, VSelect, vTooltip } from '../../../shared/ui/kit';
import { runnerInputs, type Blueprint, type Exit, type State } from '../model/blueprint';
import { addState, entryState, referencedBy } from '../model/blueprintGraph';
import BlueprintInspector from './BlueprintInspector.vue';

import type { FactoryItem } from '../model/factory';
import BlueprintSimulation from './BlueprintSimulation.vue';
import BlueprintLive from './BlueprintLive.vue';

const props = defineProps<{
  blueprint?: Blueprint;
  profile: 'lite' | 'full';
  mode: 'edit' | 'simulate' | 'live';
  items?: FactoryItem[];
  liveError?: boolean;
  teamReview?: boolean;
  revision?: string;
}>();
const emit = defineEmits<{ select: [id: string | null] }>();
const collapsed = ref(false);
const editing = computed(() => props.mode === 'edit');
const simulation = ref('');
const active = computed(() => props.mode === 'simulate' ? simulation.value : selected.value);

const flowId = useId();
const { fitView, dimensions, zoomIn, zoomOut } = useVueFlow(flowId);
const panel = ref<'project' | 'step' | 'events' | 'add'>('project');
const selected = ref<string | null>(null);
const positions = new Map<string, { x: number; y: number }>();
const selectedExit = shallowRef<Exit>();
const selectedStage = computed(() => props.blueprint?.stages.find(stage => stage.state === selected.value));
const exitIndex = computed(() => {
  const index = selectedExit.value && selectedStage.value?.exits.indexOf(selectedExit.value);
  return index === -1 ? undefined : index;
});
const confirming = ref(false);
const newId = ref('');
const sourceId = ref<string>();
const kind = ref<State['kind']>('work');
const kinds = computed(() => [
  { value: 'work', label: t('factory.editor.work') },
  { value: 'human', label: t('factory.control.humanStage') },
  { value: 'end', label: t('factory.editor.end') },
]);
const reserved = computed(() => kind.value === 'work' && runnerInputs.includes(newId.value));
const validId = computed(() => !reserved.value && /^[a-z][a-z0-9_-]*$/.test(newId.value) &&
  ![...props.blueprint?.states ?? [], ...props.blueprint?.stages ?? []].some(item =>
    item.id.toLowerCase().replace(/[^a-z0-9]/g, '_') === newId.value.replaceAll('-', '_')));
const reference = computed(() => props.blueprint && selected.value && referencedBy(props.blueprint, selected.value));

function show(page: typeof panel.value, id: string | null = null, exit?: number) {
  collapsed.value = false;
  if (props.mode === 'simulate') return;
  panel.value = page;
  emit('select', id);
  selected.value = id;
  selectedExit.value = exit == null ? undefined : selectedStage.value?.exits[exit];
  confirming.value = false;
  newId.value = '';
  sourceId.value = undefined;
}

function fit(id?: string) {
  void nextTick(() => requestAnimationFrame(() => {
    void fitView({ nodes: id ? [id] : undefined, padding: 0.1, maxZoom: 1.15 });
  }));
}

function visit(id: string) {
  simulation.value = id;
  fit(id);
}

function focus(id: string) {
  show('step', id);
  fit(id);
}

function inspect(event: KeyboardEvent) {
  const target = event.target;
  if (!(target instanceof Element)) return;
  const id = target.getAttribute('data-id');
  if (!id) return;
  if (target.classList.contains('vue-flow__node')) show('step', id);
  if (target.classList.contains('vue-flow__edge')) {
    const edge = edges.value.find(item => item.id === id);
    if (edge) show('step', edge.source, edge.data.index);
  }
}

function create() {
  if (!props.blueprint || !validId.value) return;
  addState(props.blueprint, newId.value, kind.value, props.blueprint.stages.find(stage => stage.id === sourceId.value));
  focus(newId.value);
}

function remove() {
  const graph = props.blueprint;
  const id = selected.value;
  if (!graph || !id || reference.value) return;
  positions.delete(id);
  graph.states = graph.states.filter(item => item.id !== id);
  graph.stages = graph.stages.filter(item => item.state !== id);
  graph.gates = graph.gates.filter(item => item.state !== id);
  show('project');
  fit();
}

function connect({ source, target }: Connection) {
  const stage = props.blueprint?.stages.find(item => item.state === source);
  if (!stage || !editing.value || source === target) return;
  const index = stage.exits.findIndex(exit => !exit.when);
  const at = index < 0 ? stage.exits.length : index;
  stage.exits.splice(at, 0, index < 0 ? { to: target } : { to: target, when: { field: 'status', in: [''] } });
  show('step', source, at);
}

watch(dimensions, () => fit(active.value ?? undefined));
watch(() => props.blueprint, () => {
  positions.clear();
  show('project');
  fit();
});

watch(() => props.mode, () => {
  collapsed.value = false;
  if (props.mode !== 'simulate') fit(selected.value ?? undefined);
});
const start = computed(() => props.blueprint && entryState(props.blueprint, props.profile));
const edges = computed(() => {
  const graph = props.blueprint;
  if (!graph) return [];
  const links: { source: string; target: string; label: string; index?: number; back: boolean }[] = [];
  for (const stage of graph.stages) {
    const source = stage.state;
    if (!source) continue;
    stage.exits.forEach((exit, index) => {
      if (!exit.to) return;
      const label = exit.rounds ? '×' + exit.rounds : exit.when?.in.join(' / ') ?? '';
      links.push({ source, target: exit.to, label, index, back: !!exit.rounds });
      const fallback = exit['x-berth']?.on_exhausted;
      if (fallback && graph.session === 'per-stage') links.push({ source, target: fallback, label: t('factory.flow.exhausted'), index, back: false });
    });
  }
  for (const gate of graph.gates) {
    links.push({ source: gate.state, target: gate.approve, label: t('factory.editor.approve'), back: false });
    links.push({ source: gate.state, target: gate.reject, label: t('factory.editor.reject'), back: true });
  }
  return links.filter(link => graph.states.some(item => item.id === link.target)).map(({ source, target, label, index, back }, i) => {
    const highlighted = active.value === source && (!editing.value || exitIndex.value == null || exitIndex.value === index);
    const color = highlighted ? 'var(--vr-status-running)' : back ? 'var(--vr-status-feedback)' : 'var(--vr-color-text-muted)';
    return {
      id: String(i), source, target, type: 'smoothstep', data: { index }, markerEnd: MarkerType.ArrowClosed,
      sourceHandle: back ? 'return' : 'out', targetHandle: back ? 'back' : 'in',
      label: highlighted || back && index != null ? label : '', labelStyle: { fill: color }, labelBgStyle: { fill: 'var(--vr-color-canvas)' },
      style: { stroke: color, strokeWidth: highlighted ? 3 : 1.5, strokeDasharray: back ? '5 4' : '' }, zIndex: highlighted ? 1 : 0,
    };
  });
});
const nodes = computed(() => {
  const graph = props.blueprint;
  if (!graph) return [];
  const ordered = new Set<string>();
  const visit = (id: string) => {
    if (ordered.has(id)) return;
    ordered.add(id);
    for (const link of edges.value) {
      if (link.source === id && link.sourceHandle === 'out') visit(link.target);
    }
  };
  if (start.value) visit(start.value);
  for (const state of graph.states) visit(state.id);
  return [...ordered].map((id, i) => {
    const row = Math.floor(i / 4);
    const reverse = !!(row % 2);
    const state = graph.states.find(item => item.id === id);
    const stage = graph.stages.find(item => item.state === id);
    const current = props.mode === 'live' ? props.items?.filter(item => (!item.revision || !props.revision || item.revision === props.revision) && item.state === id.toLowerCase().replace(/[^a-z0-9]/g, '_')) : undefined;
    const reviewers = stage?.['x-berth']?.reviewers;
    const caption = (reviewers && graph.session === 'per-stage' ? reviewers.map(r => r.harness).join(' + ') + ' → Collector' : stage?.role) || kinds.value.find(option => option.value === state?.kind)?.label;
    return {
      id, type: 'stage', position: positions.get(id) ?? { x: (reverse ? 3 - i % 4 : i % 4) * 280, y: row * 140 },
      sourcePosition: reverse ? Position.Left : Position.Right,
      targetPosition: reverse ? Position.Right : Position.Left,
      data: { caption, current, kind: state?.kind, stage: !!stage, first: start.value === id },
    };
  });
});
</script>

<template>
  <div class="editor" data-testid="factory-blueprint-editor">
    <header v-if="blueprint">
      <template v-if="editing">
      <VButton size="small" :severity="panel === 'project' ? 'primary' : 'secondary'" :label="t('factory.preview.projects')" data-testid="factory-blueprint-project" @click="show('project')" />
      <VButton size="small" :severity="panel === 'events' ? 'primary' : 'secondary'" :label="t('factory.editor.events')" data-testid="factory-blueprint-events" @click="show('events')" />
      <VButton size="small" severity="secondary" :label="t('factory.preview.addStep')" data-testid="factory-blueprint-add" @click="show('add')" />
      </template>
      <div class="navigation">
        <strong v-if="mode === 'simulate'" class="current" data-testid="factory-sim-current">{{ simulation }}</strong>
        <VSelect v-else class="picker" filter :model-value="selected" :options="blueprint.states" option-value="id" option-label="id" :aria-label="t('factory.preview.steps')" :placeholder="t('factory.preview.steps')" data-testid="factory-blueprint-select" @update:model-value="focus" />
        <div class="zoom">
          <VButton size="small" severity="secondary" label="−" :aria-label="t('rules.zoomOut')" @click="zoomOut()" />
          <VButton size="small" severity="secondary" label="+" :aria-label="t('rules.zoomIn')" @click="zoomIn()" />
          <VButton v-tooltip="t('rules.fit')" size="small" severity="secondary" :aria-label="t('rules.fit')" @click="fit()">
            <template #icon><Scan :size="16" /></template>
          </VButton>
        </div>
      </div>
    </header>
    <div class="workspace" :class="{ collapsed: collapsed && blueprint }">
      <div v-if="blueprint" class="board" @keydown.enter.prevent="inspect" @keydown.space.prevent="inspect">
        <VueFlow :id="flowId" :nodes="nodes" :edges="edges" fit-view-on-init :min-zoom=".1" :auto-connect="false" :nodes-connectable="editing" :nodes-draggable="editing" :delete-key-code="null"
          @nodes-initialized="fit(active ?? undefined)" @pane-click="collapsed = true" @node-click="show('step', $event.node.id)" @connect="connect"
          @node-drag-stop="positions.set($event.node.id, { ...$event.node.position })"
          @edge-click="show('step', $event.edge.source, $event.edge.data?.index)">
          <template #node-stage="{ id, data, sourcePosition, targetPosition }">
            <div class="node" :class="[data.kind, { selected: id === active, running: data.current?.length }]" :data-testid="'factory-blueprint-' + id">
              <Handle type="target" id="in" :position="targetPosition" />
              <Handle type="target" id="back" :connectable="false" :position="Position.Bottom" />
              <strong>{{ data.first ? '▶ ' : '' }}{{ id }}</strong>
              <small v-if="data.current?.length">{{ data.current[0].key }} {{ data.current.length > 1 ? '+' + (data.current.length - 1) : '' }}</small>
              <small v-tooltip="data.caption">{{ data.caption }}</small>
              <Handle v-if="data.kind !== 'end'" type="source" id="out" :connectable="editing && data.stage" :position="sourcePosition" />
              <Handle v-if="data.kind !== 'end'" type="source" id="return" :connectable="false" :position="Position.Bottom" />
            </div>
          </template>
        </VueFlow>
      </div>
      <VButton v-if="collapsed && blueprint" class="reopen" severity="secondary" :label="active || t('factory.flow.details')" @click="collapsed = false" />
      <aside :key="mode === 'simulate' ? mode : selected ?? panel">
        <VButton v-if="blueprint" class="fold" text severity="secondary" :label="t('factory.flow.canvas')" data-testid="factory-sheet-collapse" @click="collapsed = true" />
        <template v-if="mode === 'live' && blueprint">
          <BlueprintLive :unavailable="liveError" :blueprint="blueprint" :items="items ?? []" :revision="revision" :state-id="selected" @select="focus" />
          <slot name="routes" />
        </template>
        <BlueprintSimulation v-else-if="mode === 'simulate' && blueprint && start" :blueprint="blueprint" :start="start" :team-review="teamReview" @visit="visit" />
        <slot v-else-if="panel === 'project' || !blueprint" />
        <template v-else-if="panel === 'add'">
          <label class="vr-form-field">
            <span>{{ t('factory.editor.kind') }}</span>
            <VSelect v-model="kind" :options="kinds" option-label="label" option-value="value" data-testid="factory-blueprint-kind" />
          </label>
          <label class="vr-form-field">
            <span>{{ t('factory.editor.identifier') }}</span>
            <VInputText v-model="newId" maxlength="64" placeholder="check-docs" data-testid="factory-blueprint-id" @keydown.enter.prevent="create" />
          </label>
          <small v-if="!validId">{{ t(reserved ? 'factory.editor.reserved' : 'factory.editor.idHint') }}</small>
          <label v-if="kind === 'work'" class="vr-form-field">
            <span>{{ t('factory.editor.copy') }}</span>
            <VSelect v-model="sourceId" :options="blueprint.stages" option-label="role" option-value="id" show-clear :placeholder="t('factory.preview.custom')" data-testid="factory-blueprint-source" />
          </label>
          <VButton size="small" :label="t('common.create')" :disabled="!validId" data-testid="factory-blueprint-create" @click="create" />
        </template>
        <template v-else>
          <BlueprintInspector :blueprint="blueprint" :state-id="selected" :exit-index="exitIndex" />
          <template v-if="selected">
            <VMessage v-if="confirming && reference" severity="warn">{{ t('factory.editor.referenced', { name: reference }) }}</VMessage>
            <VButton v-else-if="confirming" size="small" severity="danger" :label="t('factory.editor.confirm', { name: selected })" data-testid="factory-blueprint-confirm" @click="remove" />
            <VButton v-else text size="small" severity="danger" :label="t('factory.preview.deleteStep')" data-testid="factory-blueprint-delete" @click="confirming = true" />
            <VButton v-if="confirming" text size="small" severity="secondary" :label="t('factory.control.cancel')" @click="confirming = false" />
          </template>
        </template>
      </aside>
    </div>
  </div>
</template>

<style scoped>
.editor { container-type: inline-size; display: flex; flex-direction: column; flex: 1; min-height: 0; gap: var(--vr-space-2); font-size: var(--vr-font-size-sm); }
header, .navigation, .zoom { display: flex; gap: var(--vr-space-2); align-items: center; }
header { flex-wrap: wrap; }
.navigation { flex: 1 1 19rem; min-width: 0; }
.current { min-width: 0; overflow-wrap: anywhere; }
.picker { flex: 1; min-width: 0; max-width: 22rem; }
.zoom { margin-left: auto; }
.workspace { display: flex; min-height: 0; flex: 1; border-block: 1px solid var(--vr-color-border); }
.board { flex: 1; min-width: 0; min-height: 0; background: radial-gradient(var(--vr-color-border) 1px, transparent 1px) var(--vr-color-canvas) 0 0 / 18px 18px; }
.node { width: 214px; min-height: 78px; box-sizing: border-box; padding: var(--vr-space-3); display: grid; align-content: center; gap: var(--vr-space-1); cursor: pointer; border: 1px solid var(--vr-color-border); border-left: 4px solid var(--vr-color-text-muted); border-radius: var(--vr-radius-md); background: var(--vr-color-surface); font-size: var(--vr-font-size-base); overflow-wrap: anywhere; }
.node.human { border-left-color: var(--vr-status-feedback); }
.node.end { border-left-color: var(--vr-status-live); }
.node.selected { border-color: var(--vr-status-running); outline: 1px solid var(--vr-status-running); }
.board :deep(.vue-flow__node:focus-visible) .node { outline: 3px solid var(--vr-color-focus); }
.board :deep(.vue-flow__edge:focus-visible .vue-flow__edge-path) { stroke: var(--vr-color-focus) !important; stroke-width: 4 !important; }
.node small { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; font-family: var(--vr-font-mono); }
small { color: var(--vr-color-text-muted); }
.board :deep(.vue-flow__handle) { width: 11px; height: 11px; background: var(--vr-color-text-muted); border: 2px solid var(--vr-color-surface); }
aside { display: flex; flex-direction: column; flex: 0 0 clamp(320px, 32%, 420px); padding: var(--vr-space-3); gap: var(--vr-space-3); min-height: 0; box-sizing: border-box; overflow: auto; border-left: 1px solid var(--vr-color-border); }
aside:only-child { flex: 1; }
aside > * { flex-shrink: 0; }
.node.running { border-color: var(--vr-status-live); }
.fold, .reopen { display: none; }
@container (max-width: 740px) {
  .workspace { position: relative; flex-direction: column; }
  aside { flex: 0 0 66%; border-left: none; border-top: 1px solid var(--vr-color-border); padding: 0 var(--vr-space-2) var(--vr-space-3); background: var(--vr-color-surface); border-radius: var(--vr-radius-md) var(--vr-radius-md) 0 0; }
  .fold, .reopen { display: flex; }
  .collapsed aside { display: none; }
  .reopen { position: absolute; bottom: var(--vr-space-2); align-self: center; z-index: 1; }
  .fold { width: 100%; --p-button-text-secondary-color: var(--vr-color-text); }

}
</style>
