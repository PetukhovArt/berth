<script setup lang="ts">
import '@vue-flow/core/dist/style.css';
import { computed, watch } from 'vue';
import { useVueFlow, VueFlow } from '@vue-flow/core';
import type { GroupLink, RuleGroup, StepState } from '../../../entities/rule';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { layoutCanvas } from '../lib/layout';
import { provideSelectRule } from '../lib/select-scope';
import GroupNode from './GroupNode.vue';
import LaneNode from './LaneNode.vue';
import StepNode from './StepNode.vue';

const props = defineProps<{ groups: RuleGroup[]; links: GroupLink[]; selected: string | null; paints: ReadonlyMap<string, Map<string, StepState>>; live: ReadonlySet<string>; fitKey: string }>();
const emit = defineEmits<{ select: [key: string] }>();
const { t } = useI18n();

const FLOW_ID = 'berth-rule-canvas';
const FIT = { padding: 0.08, maxZoom: 1 };
const { fitView, zoomIn, zoomOut, viewport, onNodesInitialized } = useVueFlow(FLOW_ID);

const layout = computed(() => layoutCanvas(props.groups, props.links, { selected: props.selected, paints: props.paints, live: props.live, linkLabel: (work) => (work ? t('rules.link.readWork') : t('rules.link.read')) }));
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

provideSelectRule((key) => emit('select', key));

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
  </VueFlow>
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

.rule-canvas :deep(.vue-flow__edge-textbg) {
  fill: var(--vr-color-surface);
}

.rule-canvas :deep(.vue-flow__edge-text) {
  fill: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-key);
}
</style>
