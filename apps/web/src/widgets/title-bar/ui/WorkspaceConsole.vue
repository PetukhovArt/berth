<script setup lang="ts">
import { computed } from 'vue';
import { openApps } from '../../../entities/app';
import { openFactory } from '../../../entities/factory';
import { openRules } from '../../../entities/rule';
import { useSessionDock } from '../../../entities/session';
import { openWork } from '../../../entities/work';
import { cleanupCount, openCleanup, removing } from '../../../features/cleanup';
import { treeTab, useWorkTree } from '../../../features/work-tree';
import { isDesktop } from '../../../bridge';
import { t } from '../../../shared/lib/i18n/i18n';
import { navigate, view } from '../../../shared/model/nav';
import { sidebarCollapsed } from '../../../shared/model/sidebar';
import { Activity, BrushCleaning, ChevronRight, Factory, Layers, ListTodo, Waypoints, Workflow } from '../../../shared/ui/icons';
import { VDialog, VRowButton } from '../../../shared/ui/kit';

const visible = defineModel<boolean>('visible', { required: true });
const emit = defineEmits<{ dismiss: [] }>();
const { tabs } = useWorkTree();
const sessions = useSessionDock();

function openTasks() {
  treeTab.value = 'tasks';
  sidebarCollapsed.value = false;
  if (view.value.kind !== 'agents') void navigate({ kind: 'agents' });
}

function dockPanel(action: () => void) {
  if (view.value.kind !== 'agents') void navigate({ kind: 'agents' }).then(action);
  else action();
}

const groups = computed(() => [
  {
    key: 'work',
    label: t('titleBar.workspace.consoleWork'),
    items: [
      ...(tabs.value.some(tab => tab.id === 'tasks') ? [{ key: 'tasks', icon: ListTodo, label: t('workbench.tabTasks'), open: openTasks }] : []),
      { key: 'work', icon: Waypoints, label: t('work.title'), open: () => dockPanel(openWork) },
      { key: 'factory', icon: Factory, label: t('factory.title'), open: () => dockPanel(openFactory) },
      { key: 'rules', icon: Workflow, label: t('rules.title'), open: () => dockPanel(openRules) },
      { key: 'apps', icon: Layers, label: t('apps.title'), open: () => dockPanel(openApps) },
    ],
  },
  {
    key: 'maintenance',
    label: t('titleBar.workspace.consoleMaintenance'),
    items: [
      { key: 'metrics', icon: Activity, label: t('agents.metrics.title'), open: () => dockPanel(sessions.openMetrics) },
      ...(isDesktop && (cleanupCount.value > 0 || removing.value) ? [{ key: 'cleanup', icon: BrushCleaning, label: cleanupCount.value > 0 ? t('cleanup.buttonCount', { count: cleanupCount.value }) : t('cleanup.title'), open: openCleanup }] : []),
    ],
  },
]);

let afterClose: (() => void) | undefined;

function run(action: () => void) {
  afterClose = action;
  visible.value = false;
}

function dismiss() {
  run(() => emit('dismiss'));
}

function finishClose() {
  const action = afterClose;
  afterClose = undefined;
  action?.();
}
</script>

<template>
  <VDialog :visible="visible" modal :header="t('titleBar.workspace.consoleTitle')" :draggable="false" :style="{ width: 'min(24rem, 94vw)' }" data-testid="workspace-console" @update:visible="dismiss" @after-hide="finishClose">
    <div class="groups">
      <section v-for="group in groups" :key="group.key" :aria-label="group.label" class="group" :data-testid="`workspace-console-group-${group.key}`">
        <h3 class="label">{{ group.label }}</h3>
        <VRowButton v-for="item in group.items" :key="item.key" :data-testid="`workspace-console-${item.key}`" @click="run(item.open)">
          <template #leading><component :is="item.icon" :size="16" class="glyph" /></template>
          {{ item.label }}
          <template #trailing><ChevronRight :size="14" class="glyph" /></template>
        </VRowButton>
      </section>
    </div>
  </VDialog>
</template>

<style scoped>
.groups { display: grid; gap: var(--vr-space-3); }
.group + .group { padding-block-start: var(--vr-space-2); border-block-start: 1px solid var(--vr-color-border); }
.label { padding-inline: var(--vr-space-2); margin: var(--vr-space-1) 0; color: var(--vr-color-text-muted); font-weight: 500; font-size: var(--vr-font-size-xs); }
.glyph { color: var(--vr-color-text-muted); }
</style>
