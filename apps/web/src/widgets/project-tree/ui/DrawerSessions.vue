<script setup lang="ts">
import { computed, shallowRef } from 'vue';
import { PhoneInbox } from '../../../features/attention';
import { ChannelsSection } from '../../../features/channels';
import { startNewSession } from '../../../features/new-session';
import { useDock } from '../../../shared/model/dock';
import { usePhoneAttentionCount } from '../../../shared/model/phone-navigation-scope';
import { openSettings } from '../../../shared/model/nav';
import { Settings, SquarePen } from '../../../shared/ui/icons';
import { VIconButton, VSelect } from '../../../shared/ui/kit';
import { treeQuery, treeTab, useWorkTree, workspaceSessionQuery } from '../../../features/work-tree';
import { t } from '../../../shared/lib/i18n/i18n';
import UiInput from '../../../shared/ui/UiInput.vue';
import SessionViewControls from './SessionViewControls.vue';
import WorkspaceSessions from './WorkspaceSessions.vue';
import ProjectTree from './ProjectTree.vue';

const { berth, workspaceCounts, tabs, activeTab } = useWorkTree();
const inbox = usePhoneAttentionCount();
const section = shallowRef<'sessions' | 'inbox' | 'channels' | 'tree'>('sessions');
const counted = (label: string, count: number | string) => t('mobile.listCount', { label, count });
const sessionCount = computed(() => {
  const { shown, total } = workspaceCounts.value;
  return shown === total ? total : t('mobile.filteredCount', { shown, total });
});
const lists = computed(() => [
  { value: 'sessions', label: t('mobile.section.sessions'), count: sessionCount.value },
  { value: 'inbox', label: t('mobile.section.inbox'), count: inbox?.value ?? 0 },
  { value: 'channels', label: t('attention.channels.title') },
  ...tabs.value.map(tab => tab.id === 'sessions'
    ? { value: 'projects', label: t('workbench.firstRun.projects'), count: tab.count }
    : { value: tab.id, label: tab.label, count: tab.count }),
].map(item => ({ ...item, display: item.count === undefined ? item.label : counted(item.label, item.count) })));
const selected = computed(() => section.value !== 'tree' ? section.value : activeTab.value === 'sessions' ? 'projects' : activeTab.value);

function selectList(value: unknown) {
  if (value === 'sessions' || value === 'inbox' || value === 'channels') {
    section.value = value;
    return;
  }
  const tab = tabs.value.find(item => item.id === (value === 'projects' ? 'sessions' : value));
  if (!tab) return;
  treeTab.value = tab.id;
  section.value = 'tree';
}
const { drawerOpen } = useDock();
const projects = computed(() => [...(berth?.entities.value.projects.values() ?? [])]);
const selectedLabel = computed(() => lists.value.find(item => item.value === selected.value)?.label ?? t('mobile.section.sessions'));
const searchLabel = computed(() => t('workbench.viewSearch', { view: selectedLabel.value }));
const searchQuery = computed({
  get: () => section.value === 'tree' ? treeQuery.value : workspaceSessionQuery.value,
  set: (value: string) => {
    if (section.value === 'tree') treeQuery.value = value;
    else workspaceSessionQuery.value = value;
  },
});
</script>

<template>
  <div class="lists">
    <VSelect class="vr-title-select" :model-value="selected" :options="lists" option-label="display" option-value="value" append-to="self"
      :aria-label="t('workbench.workspaceView')" data-testid="mobile-list" @update:model-value="selectList" />
    <SessionViewControls v-if="section === 'sessions'" workspace :projects="projects" />
  </div>
  <PhoneInbox v-if="section === 'inbox'" />
  <div v-else-if="section === 'channels'" class="sessions" data-focus-scroll>
    <ChannelsSection standalone />
  </div>
  <ProjectTree v-else-if="section === 'tree'" class="drawer-tree" embedded />
  <div v-else class="sessions" data-focus-scroll>
    <WorkspaceSessions v-if="workspaceCounts.shown" />
    <p v-else class="empty" role="status">{{ t('common.noResults') }}</p>
  </div>
  <div class="tools">
    <VIconButton class="settings" :label="t('mobile.section.settings')" data-testid="mobile-nav-settings" @click="drawerOpen = false; openSettings()">
      <template #icon><Settings :size="22" /></template>
    </VIconButton>
    <div v-if="section === 'sessions' || section === 'tree'" class="search">
      <UiInput v-model="searchQuery" class="query" type="search" :placeholder="t('common.search')" :aria-label="searchLabel" :data-testid="section === 'sessions' ? 'mobile-session-search' : 'tree-filter'" />
    </div>
    <VIconButton class="create" :label="t('agents.newSession.action')" data-testid="mobile-new-session" @click="drawerOpen = false; startNewSession()">
      <template #icon><SquarePen :size="21" /></template>
    </VIconButton>
  </div>
</template>

<style scoped>
.lists, .tools, .search { display: flex; align-items: center; justify-content: space-between; }
.lists { flex: none; gap: var(--vr-space-2); }
.lists .vr-title-select { min-width: 0; }
.lists :deep(.filters-trigger) {
  width: var(--vr-size-touch);
  height: var(--vr-size-touch);
  border-radius: var(--vr-radius-full);
  background: color-mix(in srgb, var(--vr-color-text) 6%, transparent);
  border: none;
  box-shadow: var(--vr-phone-shadow);
}
.lists :deep(.filter-content svg) { width: 18px; height: 18px; }
.lists :deep(.filter-dot) { inset-block-start: 7px; inset-inline-end: 8px; }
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
  font: 400 max(16px, 1.05rem)/1.4 var(--vr-font-family);
  background: transparent;
  border: none;
  box-shadow: none;
}
.search:focus-within { outline: 2px solid var(--vr-color-focus); }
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
.sessions :deep(.guide) { display: none; }
.sessions :deep(:is(.node, .toggle, .row-button)) { border-radius: 16px; }
.sessions :deep(.node[data-selected='true']) { box-shadow: none; }
.sessions :deep(.session .more) { pointer-events: auto; top: 50%; background: transparent; transform: translateY(-50%); }
.drawer-tree :deep(.scroll) { padding-inline: 0; scrollbar-width: none; }
.drawer-tree :deep(.guide) { display: none; }
.drawer-tree :deep(.node),
.drawer-tree :deep(.toggle) { border-radius: 16px; }
.drawer-tree :deep(.node[data-kind='mr'] > .toggle:has(.meta)) { padding-block: 8px; }
</style>
