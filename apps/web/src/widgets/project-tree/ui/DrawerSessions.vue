<script setup lang="ts">
import { computed } from 'vue';
import { useWorkTree, workspaceSessionQuery } from '../../../features/work-tree';
import { t } from '../../../shared/lib/i18n/i18n';
import UiInput from '../../../shared/ui/UiInput.vue';
import SessionViewControls from './SessionViewControls.vue';
import WorkspaceSessions from './WorkspaceSessions.vue';

const { berth, workspaceCounts } = useWorkTree();
const projects = computed(() => [...(berth?.entities.value.projects.values() ?? [])]);
const searchLabel = computed(() => t('workbench.viewSearch', { view: t('mobile.section.sessions') }));
</script>

<template>
  <div class="tools">
    <UiInput v-model="workspaceSessionQuery" class="query" type="search" :placeholder="searchLabel" :aria-label="searchLabel" data-testid="mobile-session-search" />
    <SessionViewControls workspace :projects="projects" />
  </div>
  <div class="sessions" data-focus-scroll>
    <WorkspaceSessions v-if="workspaceCounts.shown" />
    <p v-else class="empty" role="status">{{ t('common.noResults') }}</p>
  </div>
</template>

<style scoped>
.tools {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
}
.tools .query {
  flex: 1;
  min-width: 0;
  min-height: var(--vr-size-touch);
  font-size: max(16px, var(--vr-font-size-sm));
  border-radius: var(--vr-radius-full);
}
.sessions {
  flex: 1;
  min-height: 0;
  overflow: auto;
  overscroll-behavior: contain;
}
.empty { text-align: center; color: var(--vr-color-text-muted); }
</style>
