<script setup lang="ts">
import '@vue-flow/core/dist/style.css';
import { computed, watch } from 'vue';
import type { DockviewPanelApi } from 'dockview-vue';
import { useVueFlow, VueFlow } from '@vue-flow/core';
import { openReview } from '../../../entities/merge-request';
import { openChannelFor } from '../../../entities/session';
import type { Turn } from '../../../entities/work';
import { openUrl, useConnectors } from '../../../shared/api/connectors/api';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { RefreshCw, Scan } from '../../../shared/ui/icons';
import { VButton, VMessage, vTooltip } from '../../../shared/ui/kit';
import { layoutWork, TURN_COLOR, type WorkNodeData } from '../lib/layout';
import { useWorkMap } from '../model/workMap';
import WorkNode from './WorkNode.vue';

const props = defineProps<{ panel?: DockviewPanelApi }>();
const { t, formatTime } = useI18n();
const { map, failure, loading, updatedAt, refresh } = useWorkMap(props.panel);
const { connectors } = useConnectors();

const FLOW_ID = 'berth-work-canvas';
const FIT = { padding: 0.08, maxZoom: 1 };
const { fitView, onNodesInitialized } = useVueFlow(FLOW_ID);
const layout = computed(() => (map.value ? layoutWork(map.value) : { nodes: [], edges: [] }));
const empty = computed(() => map.value !== null && layout.value.nodes.length === 0);
const turns: Turn[] = ['owner', 'ci', 'reviewer', 'merge', 'factory'];

let fitPending = true;
watch(
  () => layout.value.nodes.map((node) => node.id).join(','),
  () => (fitPending = true),
);
onNodesInitialized(() => {
  if (!fitPending) return;
  fitPending = false;
  void fitView(FIT);
});

function open(data: WorkNodeData) {
  if (data.kind === 'mr') {
    const github = connectors.value.find((connector) => connector.kind === 'github');
    if (github) openReview({ connector: github.id, project: data.mr.project, number: data.mr.number }, `${data.mr.label} ${data.mr.title}`);
    else void openUrl(data.mr.url);
    return;
  }
  if (data.turn === 'factory' || data.issue.state) void openChannelFor(data.issue.key);
  else void openUrl(data.issue.url);
}
</script>

<template>
  <div class="work" data-testid="work-view">
    <div class="toolbar vr-toolbar">
      <span class="title vr-wide-only">{{ t('work.title') }}</span>
      <span class="legend" role="list" :aria-label="t('work.legend')">
        <span v-for="turn in turns" :key="turn" class="entry" role="listitem"><span class="dot" :style="{ background: TURN_COLOR[turn] }" aria-hidden="true" />{{ t(`work.turn.${turn}`) }}</span>
      </span>
      <span class="spacer" />
      <span v-if="updatedAt" class="subtle vr-wide-only" data-testid="work-updated">{{ t('work.updated', { time: formatTime(updatedAt) }) }}</span>
      <VButton v-tooltip="t('work.fit')" text severity="secondary" size="small" :aria-label="t('work.fit')" data-testid="work-fit" @click="fitView(FIT)">
        <template #icon><Scan :size="14" /></template>
      </VButton>
      <VButton severity="secondary" size="small" :label="t('work.refresh')" :aria-label="t('work.refresh')" :loading="loading" data-testid="work-refresh" @click="refresh()">
        <template #icon><RefreshCw :size="13" /></template>
      </VButton>
    </div>
    <VMessage v-if="failure" severity="error" size="small" data-testid="work-failed">{{ t('work.failed', { message: failure }) }}</VMessage>
    <p v-if="empty" class="subtle empty" data-testid="work-empty">{{ t('work.empty') }}</p>
    <VueFlow
      :id="FLOW_ID"
      class="canvas"
      :nodes="layout.nodes"
      :edges="layout.edges"
      :nodes-draggable="false"
      :nodes-connectable="false"
      :elements-selectable="false"
      :zoom-on-double-click="false"
      :min-zoom="0.2"
      :max-zoom="1.6"
      data-testid="work-canvas"
    >
      <template #node-work="{ data }"><WorkNode :data="data" @open="open(data)" /></template>
    </VueFlow>
  </div>
</template>

<style scoped>
.work {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
  background: var(--vr-color-canvas);
}

.toolbar {
  flex: none;
  gap: 10px;
  min-height: 44px;
  padding: 0 12px 0 var(--vr-space-4);
  border-bottom: 1px solid var(--vr-color-border);
  background: var(--vr-color-surface);
}

.title {
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
}

.legend {
  display: inline-flex;
  flex-wrap: wrap;
  gap: 4px 12px;
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
}

.entry {
  display: inline-flex;
  align-items: center;
  gap: 5px;
}

.dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
}

.spacer {
  flex: 1;
}

.subtle {
  margin: 0;
  color: var(--vr-color-text-subtle);
  font-size: var(--vr-font-size-xs);
}

.empty {
  padding: var(--vr-space-4);
}

.canvas {
  flex: 1;
  min-height: 0;
  background-color: var(--vr-color-canvas);
  background-image: radial-gradient(var(--vr-color-border-strong) 1px, transparent 1.2px);
  background-size: 18px 18px;
}

.canvas :deep(.vue-flow__node) {
  padding: 0;
  border: 0;
  background: none;
}

.canvas :deep(.work-edge .vue-flow__edge-path) {
  stroke: var(--vr-color-text-subtle);
  stroke-width: 1.3;
}
</style>
