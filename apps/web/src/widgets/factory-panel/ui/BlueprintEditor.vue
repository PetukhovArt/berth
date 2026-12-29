<script setup lang="ts">
import '@vue-flow/core/dist/style.css';
import { computed, nextTick, onScopeDispose, ref, shallowRef, useId, watch } from 'vue';
import { changeLink, fallbackHandles, type BlueprintLink } from '../model/blueprintLinks';
import { ConnectionMode, type EdgeMouseEvent, type EdgeUpdateEvent, Handle, MarkerType, Position, useVueFlow, VueFlow, type Connection } from '@vue-flow/core';
import { t } from '../../../shared/lib/i18n/i18n';
import { Scan } from '../../../shared/ui/icons';
import { VButton, VInputText, VSelect, vTooltip } from '../../../shared/ui/kit';
import { runnerInputs, type Blueprint, type Exit, type State } from '../model/blueprint';
import { addState, entryState } from '../model/blueprintGraph';
import { addStage, blankBlueprint, setStart, startIfMissing, uniqueId } from '../model/blueprintPalette';
import BlueprintPalette from './BlueprintPalette.vue';
import { removeState } from '../model/blueprintRemoval';
import BlueprintInspector from './BlueprintInspector.vue';

import type { FactoryItem } from '../model/factory';
import BlueprintSimulation from './BlueprintSimulation.vue';
import BlueprintLive from './BlueprintLive.vue';

const props = defineProps<{
  blueprint?: Blueprint;
  library: Blueprint['stages'];
  profile: 'lite' | 'full';
  mode: 'edit' | 'simulate' | 'live';
  items?: FactoryItem[];
  liveError?: boolean;
  teamReview?: boolean;
  revision?: string;
}>();
const emit = defineEmits<{ scratch: []; select: [id: string | null] }>();
const paletteOpen = ref(true);
const collapsed = ref(false);
const editing = computed(() => props.mode === 'edit');
const simulation = ref('');
const active = computed(() => props.mode === 'simulate' ? simulation.value : selected.value);

const flowId = useId();
const { screenToFlowCoordinate, setViewport, fitView, dimensions, zoomIn, zoomOut } = useVueFlow(flowId);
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

let dropped = false;

function initialized() {
  if (!dropped) fit(editing.value ? undefined : active.value ?? undefined);
  dropped = false;
}

function fit(id?: string) {
  void nextTick(() => requestAnimationFrame(() => {
    if (!props.blueprint?.states.length) return;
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

function scratch() {
  const graph = props.blueprint;
  if (!graph) {
    emit('scratch');
    return;
  }
  checkpoint();
  paletteOpen.value = true;
  for (const key of Object.keys(graph)) Reflect.deleteProperty(graph, key);
  Object.assign(graph, blankBlueprint());
  positions.clear();
  void setViewport({ x: 0, y: 0, zoom: 1 });
  show('project');
  collapsed.value = true;
}

function changeStart() {
  if (!selected.value || !props.blueprint) return;
  checkpoint();
  setStart(props.blueprint, selected.value);
}

function freePosition() {
  const occupied = [...positions.values()];
  for (let i = 0; ; i++) {
    const x = (i % 4) * 280;
    const y = Math.floor(i / 4) * 140;
    if (!occupied.some(point => Math.abs(point.x - x) < 230 && Math.abs(point.y - y) < 100)) return { x, y };
  }
}

function add(key: string, position?: { x: number; y: number }) {
  const graph = props.blueprint;
  if (!editing.value || !graph) return;
  const stage = props.library.find(item => item.id === key);
  if (!stage && key !== ':human' && key !== ':end') return;
  checkpoint();
  let id: string;
  if (stage) {
    id = addStage(graph, stage);
  } else {
    const base = key === ':human' ? 'gate' : 'closed';
    id = uniqueId(graph, base);
    addState(graph, id, key === ':human' ? 'human' : 'end');
  }
  dropped = !!position;
  positions.set(id, position ?? freePosition());
  show('step', id);
}

function dragOver(event: DragEvent) {
  if (!editing.value || !event.dataTransfer?.types.includes('application/berth-step')) return;
  event.preventDefault();
  event.dataTransfer.dropEffect = 'copy';
}

function drop(event: DragEvent) {
  const key = event.dataTransfer?.getData('application/berth-step');
  if (!key || !editing.value) return;
  event.preventDefault();
  const point = screenToFlowCoordinate({ x: event.clientX, y: event.clientY });
  add(key, { x: point.x - 107, y: point.y - 39 });
}

function create() {
  if (!props.blueprint || !validId.value) return;
  checkpoint();
  addState(props.blueprint, newId.value, kind.value, props.blueprint.stages.find(stage => stage.id === sourceId.value));
  if (kind.value === 'work') startIfMissing(props.blueprint, newId.value);
  positions.set(newId.value, freePosition());
  show('step', newId.value);
}

const editor = ref<HTMLElement>();
const history = shallowRef<{ graph: string; positions: typeof positions; selected: string | null }[]>([]);

function checkpoint() {
  if (!props.blueprint) return;
  editor.value?.focus({ preventScroll: true });
  const snapshot = { graph: JSON.stringify(props.blueprint), positions: new Map(positions), selected: selected.value };
  history.value = [...history.value.slice(-29), snapshot];
}

function undo() {
  const snapshot = history.value.at(-1);
  const graph = props.blueprint;
  if (!graph || !snapshot || !editing.value) return;
  editor.value?.focus({ preventScroll: true });
  history.value = history.value.slice(0, -1);
  const restored: Blueprint = JSON.parse(snapshot.graph);
  for (const key of Object.keys(graph)) if (!Object.hasOwn(restored, key)) Reflect.deleteProperty(graph, key);
  Object.assign(graph, restored);
  positions.clear();
  for (const [id, point] of snapshot.positions) positions.set(id, point);
  show(snapshot.selected ? 'step' : 'project', snapshot.selected);
  fit();
}

function remove() {
  const graph = props.blueprint;
  const id = selected.value;
  if (!graph || !id || !editing.value) return;
  checkpoint();
  positions.delete(id);
  removeState(graph, id, start.value);
  show('project');
  fit();
}

function shortcut(event: KeyboardEvent) {
  if (!editing.value || event.defaultPrevented || event.isComposing || event.altKey || event.shiftKey) return;
  if (!(event.target instanceof Element) || event.target.closest('input, textarea, select, [contenteditable], [role="combobox"], [role="textbox"]')) return;
  if (event.ctrlKey || event.metaKey) {
    if (event.code !== 'KeyZ' || !history.value.length) return;
    event.preventDefault();
    undo();
  } else if (selected.value && (event.key === 'Delete' || event.key === 'Backspace')) {
    event.preventDefault();
    confirming.value = true;
  }
}

function connect(connection: Connection | null, previous?: BlueprintLink) {
  if (!props.blueprint || !editing.value) return;
  const apply = changeLink(props.blueprint, connection, previous);
  if (!apply) return;
  checkpoint();
  const { source, index } = apply();
  show('step', source, index);
}

let drag: { start: MouseEvent; link: BlueprintLink; controller: AbortController } | undefined;

function cancelDrag() {
  drag?.controller.abort();
  drag = undefined;
}

onScopeDispose(cancelDrag);
watch([editing, () => props.blueprint], cancelDrag);

function startDrag({ event, edge }: EdgeMouseEvent) {
  cancelDrag();
  if (!editing.value || !(event instanceof MouseEvent)) return;
  const link = edges.value.find(item => item.id === edge.id);
  if (!link) return;
  const controller = new AbortController();
  drag = { start: event, link: { ...link, index: link.data.index }, controller };
  window.addEventListener('keydown', key => {
    if (key.key === 'Escape') cancelDrag();
  }, { capture: true, signal: controller.signal });
  window.addEventListener('blur', cancelDrag, { signal: controller.signal });
}

function updateLink({ connection }: EdgeUpdateEvent) {
  const current = drag;
  cancelDrag();
  if (current) connect(connection, current.link);
}

const connectionRadius = 20;

function finishDrag({ event }: EdgeMouseEvent) {
  const current = drag;
  cancelDrag();
  if (!current || !(event instanceof MouseEvent) || !(event.target instanceof Element)) return;
  const { start, link } = current;
  if (Math.hypot(event.clientX - start.clientX, event.clientY - start.clientY) < 6) return;
  const pane = event.target;
  if (!pane.matches('.vue-flow__pane') || !(start.target instanceof Element)) return;
  const flow = pane.closest('.vue-flow');
  if (!flow || start.target.closest('.vue-flow') !== flow) return;
  for (const handle of flow.querySelectorAll<HTMLElement>('.vue-flow__handle')) {
    const rect = handle.getBoundingClientRect();
    if (Math.hypot(event.clientX - rect.x - rect.width / 2, event.clientY - rect.y - rect.height / 2) <= connectionRadius * rect.width / handle.offsetWidth) return;
  }
  connect(null, link);
}

watch(() => dimensions.value.width, () => fit(editing.value ? undefined : active.value ?? undefined));
watch(() => props.blueprint, () => {
  history.value = [];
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
  const links: { source: string; target: string; label: string; index?: number; back: boolean; handle?: string }[] = [];
  for (const stage of graph.stages) {
    const source = stage.state;
    if (!source) continue;
    stage.exits.forEach((exit, index) => {
      if (!exit.to) return;
      const label = exit.rounds ? '×' + exit.rounds : exit.when?.in.join(' / ') ?? '';
      links.push({ source, target: exit.to, label, index, back: !!exit.rounds });
      const fallback = exit['x-berth']?.on_exhausted;
      if (fallback && graph.session === 'per-stage') links.push({ source, target: fallback, handle: 'fallback-' + index, label: t('factory.flow.exhausted'), index, back: false });
    });
  }
  for (const gate of graph.gates) {
    links.push({ source: gate.state, target: gate.approve, label: t('factory.editor.approve'), back: false });
    links.push({ source: gate.state, target: gate.reject, label: t('factory.editor.reject'), back: true });
  }
  return links.filter(link => graph.states.some(item => item.id === link.target)).map(({ source, target, label, index, back, handle }) => {
    const highlighted = active.value === source && (!editing.value || exitIndex.value == null || exitIndex.value === index);
    const color = highlighted ? 'var(--vr-status-running)' : back ? 'var(--vr-status-feedback)' : 'var(--vr-color-text-muted)';
    return {
      id: [source, handle ?? back, index].join('/'), source, target, type: 'smoothstep', data: { index }, markerEnd: MarkerType.ArrowClosed,
      sourceHandle: handle ?? (back ? 'return' : 'out'), targetHandle: back ? 'back' : 'in',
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
      if (link.source === id && link.sourceHandle !== 'return') visit(link.target);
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
      data: { caption, current, kind: state?.kind, fallbacks: fallbackHandles(graph, stage?.exits ?? []), first: start.value === id },
    };
  });
});
watch(nodes, items => {
  for (const item of items) positions.set(item.id, item.position);
}, { immediate: true });
</script>

<template>
  <div ref="editor" class="editor" data-testid="factory-blueprint-editor" tabindex="-1" @keydown="shortcut">
    <header v-if="blueprint || editing">
      <VButton v-if="editing" size="small" severity="secondary" :label="t('factory.flow.scratch')" data-testid="factory-scratch" @click="scratch" />
      <template v-if="editing && blueprint">
      <VButton size="small" :severity="paletteOpen ? 'primary' : 'secondary'" :aria-pressed="paletteOpen" :label="t('factory.flow.library')" data-testid="factory-library" @click="paletteOpen = !paletteOpen" />
      <VButton size="small" :severity="panel === 'project' ? 'primary' : 'secondary'" :label="t('factory.preview.projects')" data-testid="factory-blueprint-project" @click="show('project')" />
      <VButton size="small" :severity="panel === 'events' ? 'primary' : 'secondary'" :label="t('factory.editor.events')" data-testid="factory-blueprint-events" @click="show('events')" />
      <VButton size="small" severity="secondary" :label="t('factory.preview.addStep')" data-testid="factory-blueprint-add" @click="show('add')" />
      </template>
      <div v-if="blueprint" class="navigation">
        <template v-if="editing">
          <template v-if="selected">
            <VButton v-if="confirming" size="small" severity="danger" :label="t('factory.editor.confirm', { name: selected })" data-testid="factory-blueprint-confirm" @click="remove" />
            <VButton v-else text size="small" severity="danger" :label="t('factory.preview.deleteStep')" data-testid="factory-blueprint-delete" @click="confirming = true" />
            <VButton v-if="confirming" text size="small" severity="secondary" :label="t('factory.control.cancel')" @click="confirming = false" />
          </template>
          <VButton size="small" severity="secondary" :label="t('attention.inbox.undo')" :disabled="!history.length" data-testid="factory-blueprint-undo" @click="undo" />
        </template>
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
      <div v-if="blueprint" class="canvas">
      <BlueprintPalette v-if="editing && paletteOpen" :stages="library" @add="add" />
      <div class="board" @dragover="dragOver" @drop="drop" @keydown.enter.prevent="inspect" @keydown.space.prevent="inspect">
        <VueFlow :id="flowId" :nodes="nodes" :edges="edges" :min-zoom=".1" :auto-connect="false" :connection-mode="ConnectionMode.Strict" :connection-radius="connectionRadius" :edges-updatable="editing"
          @edge-update-start="startDrag" @edge-update="updateLink" @edge-update-end="finishDrag" :nodes-connectable="editing" :nodes-draggable="editing" :delete-key-code="null"
          @nodes-initialized="initialized" @pane-click="collapsed = true" @node-click="show('step', $event.node.id)" @connect="connect"
          @node-drag-stop="positions.set($event.node.id, { ...$event.node.position })"
          @edge-click="show('step', $event.edge.source, $event.edge.data?.index)">
          <template #node-stage="{ id, data, sourcePosition, targetPosition }">
            <div class="node" :class="[data.kind, { selected: id === active, running: data.current?.length }]" :data-testid="'factory-blueprint-' + id">
              <Handle type="target" id="in" :connectable="editing" v-tooltip="editing ? t('factory.inspector.target') : undefined" :position="targetPosition" />
              <Handle type="target" id="back" v-tooltip="editing ? t('factory.inspector.target') : undefined" style="left: 30%" :connectable="editing" :position="Position.Bottom" />
              <strong>{{ data.first ? '▶ ' : '' }}{{ id }}</strong>
              <small v-if="data.current?.length">{{ data.current[0].key }} {{ data.current.length > 1 ? '+' + (data.current.length - 1) : '' }}</small>
              <small v-tooltip="data.caption">{{ data.caption }}</small>
              <Handle v-if="data.kind !== 'end'" type="source" id="out" :connectable="editing" :position="sourcePosition"
                v-tooltip="editing ? t(data.kind === 'human' ? 'factory.editor.approve' : 'factory.inspector.addExit') : undefined" />
              <Handle v-if="data.kind !== 'end'" type="source" id="return" style="left: 70%" :connectable="editing" :position="Position.Bottom"
                v-tooltip="editing ? t(data.kind === 'human' ? 'factory.editor.reject' : 'factory.inspector.rounds') : undefined" />
              <Handle v-for="(handle, i) in data.fallbacks" :key="handle" type="source" :id="handle" :position="Position.Top" v-tooltip="editing ? t('factory.flow.exhausted') : undefined"
                :style="{ left: (Number(i) + 1) * 100 / (data.fallbacks.length + 1) + '%' }" :connectable="editing" />
            </div>
          </template>
        </VueFlow>
        <span v-if="editing && !blueprint.states.length" class="empty">{{ t('factory.flow.empty') }}</span>
      </div>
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
          <VButton v-if="selectedStage && selected !== start && blueprint.session === 'per-stage'" size="small" severity="secondary" :label="t('factory.flow.setStart')" data-testid="factory-set-start" @click="changeStart" />
          <BlueprintInspector :blueprint="blueprint" :state-id="selected" :exit-index="exitIndex" />
        </template>
      </aside>
    </div>
  </div>
</template>

<style scoped>
.editor { container-type: inline-size; display: flex; flex-direction: column; flex: 1; min-height: 0; gap: var(--vr-space-2); font-size: var(--vr-font-size-sm); }
header, .navigation, .zoom { display: flex; gap: var(--vr-space-2); align-items: center; }
header { flex-wrap: wrap; }
.navigation { flex-wrap: wrap; flex: 1 1 19rem; min-width: 0; }
.current { min-width: 0; overflow-wrap: anywhere; }
.picker { flex: 1; min-width: 0; max-width: 22rem; }
.zoom { margin-left: auto; }
.workspace { display: flex; min-height: 0; flex: 1; border-block: 1px solid var(--vr-color-border); }
.canvas { display: flex; flex: 1; min-height: 0; min-width: 0; }
@container (max-width: 900px) { .canvas { flex-direction: column; } }
.empty { position: absolute; inset: 0; display: grid; place-content: center; padding: var(--vr-space-3); text-align: center; pointer-events: none; color: var(--vr-color-text-muted); }
.board { position: relative; flex: 1; min-width: 0; min-height: 0; background: radial-gradient(var(--vr-color-border) 1px, transparent 1px) var(--vr-color-canvas) 0 0 / 18px 18px; }
.node { width: 214px; min-height: 78px; box-sizing: border-box; padding: var(--vr-space-3); display: grid; align-content: center; gap: var(--vr-space-1); cursor: pointer; border: 1px solid var(--vr-color-border); border-left: 4px solid var(--vr-color-text-muted); border-radius: var(--vr-radius-md); background: var(--vr-color-surface); font-size: var(--vr-font-size-base); overflow-wrap: anywhere; }
.node.human { border-left-color: var(--vr-status-feedback); }
.node.end { border-left-color: var(--vr-status-live); }
.node.selected { border-color: var(--vr-status-running); outline: 1px solid var(--vr-status-running); }
.board :deep(.vue-flow__node:focus-visible) .node { outline: 3px solid var(--vr-color-focus); }
.board :deep(.vue-flow__edge:focus-visible .vue-flow__edge-path) { stroke: var(--vr-color-focus) !important; stroke-width: 4 !important; }
.board :deep(.vue-flow__edges:has(.vue-flow__edge.selected)) { z-index: 2 !important; }
.board :deep(.vue-flow__edge:is(:hover, .selected, :focus-visible) .vue-flow__edgeupdater) {
  fill: var(--vr-color-surface);
  stroke: var(--vr-status-running);
  stroke-width: 2;
}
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
