<script setup lang="ts">
import '@vue-flow/core/dist/style.css';
import { computed, shallowRef, useTemplateRef, watch } from 'vue';
import { useVueFlow, VueFlow } from '@vue-flow/core';
import { STEP_KINDS, type GroupLink, type InsertAt, type RuleGroup, type StepKind, type StepState } from '../../../entities/rule';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { VMenu } from '../../../shared/ui/kit';
import { layoutCanvas, type CanvasEdit } from '../lib/layout';
import { KIND_ICON } from '../lib/look';
import { provideCanvasActions } from '../lib/select-scope';
import AddNode from './AddNode.vue';
import GroupNode from './GroupNode.vue';
import LaneNode from './LaneNode.vue';
import SlotNode from './SlotNode.vue';
import StepNode from './StepNode.vue';

const props = defineProps<{
  groups: RuleGroup[];
  links: GroupLink[];
  selected: string | null;
  paints: ReadonlyMap<string, Map<string, StepState>>;
  live: ReadonlySet<string>;
  fitKey: string;
  edit: CanvasEdit | null;
  drafts: ReadonlySet<string>;
  problems: ReadonlyMap<string, ReadonlyMap<string, number>>;
}>();
const emit = defineEmits<{
  select: [key: string];
  selectNode: [key: string, path: string];
  insert: [key: string, at: InsertAt, kind: StepKind];
  move: [key: string, path: string, delta: -1 | 1];
  remove: [target: HTMLElement, key: string, path: string];
}>();
const { t } = useI18n();

const FLOW_ID = 'berth-rule-canvas';
const FIT = { padding: 0.08, maxZoom: 1 };
const { fitView, zoomIn, zoomOut, viewport, onNodesInitialized } = useVueFlow(FLOW_ID);

const layout = computed(() =>
  layoutCanvas(props.groups, props.links, {
    selected: props.selected,
    paints: props.paints,
    live: props.live,
    linkLabel: (link) => {
      const kind = link.work ? t('rules.link.readWork') : t('rules.link.read');
      if (link.change === 'add') return t('rules.proposals.edgeAdd', { kind });
      return link.change === 'remove' ? t('rules.proposals.edgeRemove', { kind }) : kind;
    },
    edit: props.edit,
    drafts: props.drafts,
    problems: props.problems,
  }),
);
let fitPending = true;
watch(
  () => props.fitKey,
  () => (fitPending = true),
);
onNodesInitialized(() => {
  if (!fitPending) return;
  fitPending = false;
  void fitView(FIT);
});

const menu = useTemplateRef<InstanceType<typeof VMenu>>('menu');
const inserting = shallowRef<{ key: string; at: InsertAt } | null>(null);
watch(
  () => props.edit?.busy,
  (busy) => {
    if (busy) menu.value?.hide();
  },
);
const kinds = computed(() =>
  STEP_KINDS.map((kind) => ({
    label: kind,
    hint: t(`rules.edit.kindHint.${kind}`),
    glyph: KIND_ICON[kind],
    testid: `rule-add-${kind}`,
    command: () => {
      const target = inserting.value;
      if (target && !(props.edit?.key === target.key && props.edit.busy)) emit('insert', target.key, target.at, kind);
    },
  })),
);

provideCanvasActions({
  select: (key) => emit('select', key),
  selectNode: (key, path) => emit('selectNode', key, path),
  insert: (event, key, at) => {
    if (props.edit?.key === key && props.edit.busy) return;
    inserting.value = { key, at };
    menu.value?.show(event);
  },
  move: (key, path, delta) => emit('move', key, path, delta),
  remove: (target, key, path) => emit('remove', target, key, path),
});

defineExpose({
  zoom: computed(() => Math.round(viewport.value.zoom * 100)),
  zoomIn: () => void zoomIn(),
  zoomOut: () => void zoomOut(),
  fit: () => void fitView(FIT),
});
</script>

<template>
  <VueFlow
    :id="FLOW_ID"
    class="rule-canvas"
    :nodes="layout.nodes"
    :edges="layout.edges"
    :nodes-draggable="false"
    :nodes-connectable="false"
    :elements-selectable="false"
    :nodes-focusable="false"
    :edges-focusable="false"
    :zoom-on-double-click="false"
    :min-zoom="0.2"
    :max-zoom="1.6"
    data-testid="rule-canvas"
  >
    <template #node-group="{ data }"><GroupNode :data="data" /></template>
    <template #node-lane="{ data }"><LaneNode :data="data" /></template>
    <template #node-step="{ data }"><StepNode :data="data" /></template>
    <template #node-add="{ data }"><AddNode :data="data" /></template>
    <template #node-slot="{ data }"><SlotNode :data="data" /></template>
  </VueFlow>
  <VMenu ref="menu" :model="kinds" :label="t('rules.edit.addStep')" data-testid="rule-add-menu" />
</template>

<style scoped>
.rule-canvas {
  width: 100%;
  height: 100%;
  background-color: var(--vr-color-canvas);
  background-image: radial-gradient(var(--vr-color-border-strong) 1px, transparent 1.2px);
  background-size: 18px 18px;
}

.rule-canvas :deep(.vue-flow__node) {
  padding: 0;
  border: 0;
  background: none;
  cursor: default;
  pointer-events: all !important;
}

.rule-canvas :deep(.step-edge .vue-flow__edge-path) {
  stroke: var(--vr-color-text-subtle);
  stroke-width: 1.3;
}

.rule-canvas :deep(.link-edge .vue-flow__edge-path) {
  stroke: var(--vr-color-text-muted);
  stroke-width: 1.5;
}

.rule-canvas :deep(.link-edge.dashed .vue-flow__edge-path) {
  stroke-dasharray: 5 4;
}

.rule-canvas :deep(.link-edge.proposed .vue-flow__edge-path) {
  stroke: var(--vr-status-running);
  stroke-dasharray: 5 4;
}

.rule-canvas :deep(.link-edge.proposed .vue-flow__edge-text) {
  fill: var(--vr-status-running);
}

.rule-canvas :deep(.link-edge.struck .vue-flow__edge-path) {
  stroke: var(--vr-status-crashed);
  stroke-dasharray: 2 4;
  opacity: 0.7;
}

.rule-canvas :deep(.link-edge.struck .vue-flow__edge-text) {
  fill: var(--vr-status-crashed);
  text-decoration: line-through;
}

.rule-canvas :deep(.vue-flow__edge-textbg) {
  fill: var(--vr-color-surface);
}

.rule-canvas :deep(.vue-flow__edge-text) {
  fill: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-key);
}
</style>
