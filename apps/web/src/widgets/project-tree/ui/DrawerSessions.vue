<script setup lang="ts">
import { computed } from 'vue';
import { startNewSession } from '../../../features/new-session';
import { useDock } from '../../../shared/model/dock';
import { openSettings } from '../../../shared/model/nav';
import { Settings, SquarePen } from '../../../shared/ui/icons';
import { VIconButton } from '../../../shared/ui/kit';
import { useWorkTree, workspaceSessionQuery } from '../../../features/work-tree';
import { t } from '../../../shared/lib/i18n/i18n';
import UiInput from '../../../shared/ui/UiInput.vue';
import SessionViewControls from './SessionViewControls.vue';
import WorkspaceSessions from './WorkspaceSessions.vue';

const { berth, workspaceCounts } = useWorkTree();
const { drawerOpen } = useDock();
const projects = computed(() => [...(berth?.entities.value.projects.values() ?? [])]);
const searchLabel = computed(() => t('workbench.viewSearch', { view: t('mobile.section.sessions') }));
</script>

<template>
  <div class="sessions" data-focus-scroll>
    <WorkspaceSessions v-if="workspaceCounts.shown" />
    <p v-else class="empty" role="status">{{ t('common.noResults') }}</p>
  </div>
  <div class="tools">
    <VIconButton class="settings" :label="t('mobile.section.settings')" data-testid="mobile-nav-settings" @click="drawerOpen = false; openSettings()">
      <template #icon><Settings :size="22" /></template>
    </VIconButton>
    <div class="search">
      <UiInput v-model="workspaceSessionQuery" class="query" type="search" :placeholder="t('common.search')" :aria-label="searchLabel" data-testid="mobile-session-search" />
      <SessionViewControls workspace :projects="projects" />
    </div>
    <VIconButton class="create" :label="t('agents.newSession.action')" data-testid="mobile-new-session" @click="drawerOpen = false; startNewSession()">
      <template #icon><SquarePen :size="21" /></template>
    </VIconButton>
  </div>
</template>

<style scoped>
.tools, .search { display: flex; align-items: center; }
.tools { gap: 10px; padding: 4px; }
.search { min-width: 0; flex: 1; padding-inline-end: 3px; }
.tools .settings, .tools .create, .search {
  min-height: 48px;
  border-radius: var(--vr-radius-full);
  background: color-mix(in srgb, var(--vr-color-text) 7%, transparent);
  box-shadow: var(--vr-phone-shadow);
}
.tools .query {
  min-width: 0;
  flex: 1;
  padding-inline: 16px 0;
  font: 400 max(16px, 1.05rem)/1.4 system-ui, sans-serif;
  background: transparent;
  border: none;
  box-shadow: none;
}
.search:focus-within { outline: 1px solid var(--vr-color-focus); }
.tools :deep(.filters-trigger) { border-radius: var(--vr-radius-full); border: none; background: transparent; }
.tools :deep(.filter-content svg) { width: 18px; height: 18px; }
.tools .settings, .tools .create { flex: 0 0 48px; color: var(--vr-color-text); }
.tools .create {
  background: var(--vr-color-text);
  color: var(--vr-color-surface);
}
.sessions {
  flex: 1;
  min-height: 0;
  overflow: auto;
  overscroll-behavior: contain;
  scrollbar-width: none;
}
.empty { text-align: center; color: var(--vr-color-text-muted); }
.sessions :deep(.session .row-button) {
  min-height: 48px;
  padding-inline-start: 10px;
  font: 400 max(16px, 1.0625rem)/1.4 system-ui, sans-serif;
  border-radius: 16px;
}
.sessions :deep(.node[data-kind='session'][aria-level='2']) { padding-inline-start: 0; }
.sessions :deep(.node[data-selected='true']) { box-shadow: none; border-radius: 16px; }
.sessions :deep(.node[data-kind='session'] .guide) { display: none; }
.sessions :deep(.session .more) { pointer-events: auto; top: 50%; transform: translateY(-50%); }
.sessions :deep(.vr-section-toggle) { color: var(--vr-color-text-muted); }
</style>
