<script setup lang="ts">
import '@vue-flow/core/dist/style.css';
import { computed, nextTick, onScopeDispose, ref, useId, watch } from 'vue';
import { Handle, MarkerType, Position, useVueFlow, VueFlow } from '@vue-flow/core';
import { openChannelFor, onRuleRun } from '../../../entities/session';
import { t } from '../../../shared/lib/i18n/i18n';
import { VButton, VSelect, VTag } from '../../../shared/ui/kit';
import { useIntakes } from '../model/intake';
import { selectedProject } from '../model/preview';
import type { FactoryItem } from '../model/factory';

const props = defineProps<{ items: FactoryItem[] }>();
const emit = defineEmits<{ refresh: [] }>();
const { rows, error, refresh } = useIntakes();
const installed = computed(() => rows.value.filter(row => row.entry));
const project = computed(() => installed.value.find(row => row.id === selectedProject.value) ?? installed.value[0]);
const entry = computed(() => project.value?.entry);
const roles = computed(() => entry.value?.coordinator.follow_roles?.roles ?? []);
const lite = ref(true);
const hasLite = computed(() => roles.value.some(role => role.state === 'lite_plan'));
const visibleRoles = computed(() => roles.value.filter(role => role.state.startsWith('lite_') === (hasLite.value && lite.value)));
const items = computed(() => props.items.filter(item => item.key.startsWith(entry.value?.source.tracker + '#')));
const flowId = useId();
const { fitView, dimensions } = useVueFlow(flowId);
const expanded = ref(false);
function fit() {
  void nextTick(() => requestAnimationFrame(() => { void fitView({ padding: 0.18, maxZoom: 1.65 }); }));
}
watch([dimensions, expanded, lite, entry], fit);
function reload() {
  void refresh();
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
    ? [{ source: stage.state, target: exit.to, condition: exit.when?.in?.join(' / ') ?? '' }]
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
    const position = { x: (reverse ? 2 - column : column) * 375, y: row * 210 };
    const matching = items.value.filter(item => item.state === id);
    return {
      id, position, type: 'stage',
      data: {
        role: role?.role, items: matching, reverse, number: index + 1,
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
</script>

<template>
  <Teleport to="body" :disabled="!expanded">
    <section class="monitor" :class="{ expanded }" data-testid="factory-monitor" @keydown.esc="expanded = false">
      <header>
        <VSelect v-if="installed.length" :model-value="project?.id" :options="installed" option-label="name" option-value="id" :aria-label="t('factory.preview.projects')" data-testid="factory-monitor-project" @update:model-value="selectedProject = $event" />
        <template v-if="entry && project">
          <VTag :severity="project.enabled ? 'success' : 'secondary'" :value="t(project.enabled ? 'factory.control.open' : 'factory.control.closed')" />
          <span>{{ [project.workspace, entry.source.tracker, project.label, entry.source.revision.slice(0, 8)].filter(Boolean).join(' · ') }}</span>
          <span>{{ [entry.coordinator.harness, entry.coordinator.model, entry.coordinator.effort, entry.coordinator.base].filter(Boolean).join(' · ') }}</span>
          <span v-if="hasLite">{{ t('factory.control.path') }}</span>
          <VButton v-if="hasLite" size="small" :severity="lite ? 'primary' : 'secondary'" :aria-pressed="lite" label="Lite" data-testid="factory-path-lite" @click="lite = true" />
          <VButton v-if="hasLite" size="small" :severity="lite ? 'secondary' : 'primary'" :aria-pressed="!lite" label="Full" data-testid="factory-path-full" @click="lite = false" />
        </template>
        <VButton size="small" text :label="t('rules.fit')" @click="fit" />
        <VButton size="small" text :label="t('factory.refresh')" @click="reload" />
        <VButton size="small" severity="secondary" :label="t(expanded ? 'factory.preview.collapse' : 'factory.preview.expand')" data-testid="factory-monitor-expand" @click="expanded = !expanded" />
      </header>
      <p v-if="error || !entry || !roles.length">{{ error || t(entry ? 'factory.control.noRoles' : 'factory.control.missing') }}</p>
      <template v-else>
        <p v-if="project?.problem">{{ project.problem }}</p>
        <div class="board">
          <VueFlow :id="flowId" :nodes="graph.nodes" :edges="graph.edges" fit-view-on-init :min-zoom=".1" :nodes-draggable="false" :nodes-connectable="false" :delete-key-code="null" @nodes-initialized="fit">
            <template #node-stage="{ id, data }">
              <div class="stage" :class="{ active: data.items.length, waiting: data.waiting }" :data-testid="'factory-stage-' + id">
                <Handle type="target" id="in" :position="data.reverse ? Position.Right : Position.Left" />
                <Handle type="target" id="back" :position="Position.Bottom" />
                <strong>{{ data.number }} · {{ id.replaceAll('_', ' ') }}</strong>
                <small>{{ data.role || t('factory.control.transition') }}</small>
                <VButton v-for="item in data.items.slice(0, 2)" :key="item.key" text size="small" :label="item.key" @click="openChannelFor(item.key)" />
                <Handle type="source" id="out" :position="data.reverse ? Position.Left : Position.Right" />
                <Handle type="source" id="return" :position="Position.Bottom" />
              </div>
            </template>
          </VueFlow>
        </div>
        <footer>
          <span>{{ t('factory.control.items') }} · {{ items.length }}</span>
          <VButton v-for="item in items" :key="item.key" text size="small" :label="item.key + ' · ' + item.state" @click="openChannelFor(item.key)" />
        </footer>
      </template>
    </section>
  </Teleport>
</template>

<style scoped>
.monitor { display: flex; flex-direction: column; min-height: 0; flex: 1; background: var(--vr-color-canvas); color: var(--vr-color-text); font-size: var(--vr-font-size-sm); }
.expanded { position: fixed; inset: 0; z-index: 900; }
header, footer { display: flex; align-items: center; flex-wrap: wrap; gap: var(--vr-space-3); padding: var(--vr-space-3); background: var(--vr-color-surface); }
footer { max-height: 20%; overflow: auto; }
p { padding: var(--vr-space-3); }
.board { flex: 1; min-height: 0; background: radial-gradient(var(--vr-color-border) 1px, transparent 1px) 0 0 / 18px 18px; }
.stage { display: grid; gap: var(--vr-space-2); width: 235px; min-height: 85px; align-content: center; padding: var(--vr-space-3); background: var(--vr-color-surface); border: 1px solid var(--vr-color-border); border-radius: var(--vr-radius-md); overflow-wrap: anywhere; }
.stage.active { border-color: var(--vr-status-running); box-shadow: inset 4px 0 var(--vr-status-running); }
.stage.waiting { border-color: var(--vr-status-feedback); box-shadow: inset 4px 0 var(--vr-status-feedback); }
small, span { color: var(--vr-color-text-muted); }
.board :deep(.vue-flow__handle) { background: var(--vr-color-text-muted); }
</style>
