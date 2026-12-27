<script setup lang="ts">
import { computed, nextTick, shallowRef, useTemplateRef, watch, type Component } from 'vue';
import { PhoneInbox } from '../../../features/attention';
import { ChannelsSection } from '../../../features/channels';
import { PhoneProjects, WorkspaceSwitcher } from '../../../features/manage-workspace';
import { useOpenTeamWorkspace } from '../../../entities/session';
import { startNewSession } from '../../../features/new-session';
import { useDock } from '../../../shared/model/dock';
import { usePhoneAttentionCount } from '../../../shared/model/phone-navigation-scope';
import { openSettings } from '../../../shared/model/nav';
import { Check, ChevronDown, FolderGit2, FolderPlus, Hash, Inbox, Pin, Search, SessionsIcon, Settings, SquarePen, X } from '../../../shared/ui/icons';
import { VButton, VIconButton, VRowButton } from '../../../shared/ui/kit';
import PhoneSheet from '../../../shared/ui/PhoneSheet.vue';
import { countWorkspaceRows, treeQuery, treeTab, useWorkTree, withoutSessionIds, workspaceSessionQuery, type WorkNode } from '../../../features/work-tree';
import { t } from '../../../shared/lib/i18n/i18n';
import UiInput from '../../../shared/ui/UiInput.vue';
import { tabIcons } from '../model/tabIcons';
import SessionViewControls from './SessionViewControls.vue';
import WorkspaceSessions from './WorkspaceSessions.vue';
import ProjectTree from './ProjectTree.vue';

const { berth, workspaceRows, workspaceCounts, pinnedRows, tabs, activeTab } = useWorkTree();
const showPinned = computed(() => pinnedRows.value.length > 0 && !workspaceSessionQuery.value.trim());
const pinnedIds = computed(() => {
  const ids = new Set<string>();
  if (!showPinned.value) return ids;
  for (const group of pinnedRows.value)
    for (const node of group.children ?? []) ids.add(node.id);
  return ids;
});
const unpinnedRows = computed(() => showPinned.value ? withoutSessionIds(workspaceRows.value, pinnedIds.value) : workspaceRows.value);
const hasUnpinned = computed(() => showPinned.value ? countWorkspaceRows(unpinnedRows.value) > 0 : workspaceCounts.value.shown > 0);
const isStatusGroup = (node: WorkNode) => node.id.startsWith('session-view:status:');
const statusToneOf = (node: WorkNode) => isStatusGroup(node) ? node.id.slice('session-view:status:'.length) : node.id === 'focus:pinned' ? 'pinned' : undefined;
const asHeading = (node: WorkNode): WorkNode => ({ ...node, inert: true, defaultExpanded: true });
const drawerPinnedRows = computed(() => pinnedRows.value.map(node => node.id === 'focus:pinned' ? asHeading(node) : node));
const drawerUnpinnedRows = computed(() => {
  const rows = unpinnedRows.value;
  if (!rows.length || !rows.every(isStatusGroup)) return rows;
  if (rows.length === 1 && !showPinned.value) return rows[0]?.children ?? [];
  return rows.map(asHeading);
});
const drawerSections = computed(() => {
  const out: { key: 'pinned' | 'main'; focus: boolean; pinned: boolean; rows: WorkNode[] }[] = [];
  if (showPinned.value) out.push({ key: 'pinned', focus: true, pinned: true, rows: drawerPinnedRows.value });
  if (hasUnpinned.value) out.push({ key: 'main', focus: false, pinned: false, rows: drawerUnpinnedRows.value });
  return out;
});
const inbox = usePhoneAttentionCount();
const switcher = useTemplateRef<InstanceType<typeof WorkspaceSwitcher>>('switcher');
const projectList = useTemplateRef<InstanceType<typeof PhoneProjects>>('projectList');
const team = useOpenTeamWorkspace();
const projectQuery = shallowRef('');
const section = shallowRef<'sessions' | 'inbox' | 'channels' | 'projects' | 'tree'>('sessions');
const listSheetOpen = shallowRef(false);
const listTrigger = useTemplateRef<{ $el?: HTMLElement }>('listTrigger');
const focusListTrigger = () => listTrigger.value?.$el?.focus({ preventScroll: true });
const sessionCount = computed(() => {
  const { shown, total } = workspaceCounts.value;
  return shown === total ? total : t('mobile.filteredCount', { shown, total });
});
const lists = computed<{ value: string; label: string; count?: number | string; icon: Component }[]>(() => [
  { value: 'sessions', label: t('mobile.section.sessions'), count: sessionCount.value, icon: SessionsIcon },
  { value: 'inbox', label: t('mobile.section.inbox'), count: inbox?.value ?? 0, icon: Inbox },
  { value: 'channels', label: t('attention.channels.title'), icon: Hash },
  { value: 'projects', label: t('workbench.firstRun.projects'), icon: FolderGit2 },
  ...tabs.value.filter(tab => tab.id !== 'sessions').map(tab => ({ value: tab.id, label: tab.label, count: tab.count, icon: tabIcons[tab.id] })),
]);
const selected = computed(() => section.value !== 'tree' ? section.value : activeTab.value === 'sessions' ? 'projects' : activeTab.value);

function selectList(value: unknown) {
  if (value === 'sessions' || value === 'inbox' || value === 'channels' || value === 'projects') {
    section.value = value;
    return;
  }
  const tab = tabs.value.find(item => item.id === value);
  if (!tab) return;
  treeTab.value = tab.id;
  section.value = 'tree';
}
const { drawerOpen } = useDock();
const projects = computed(() => [...(berth?.entities.value.projects.values() ?? [])]);
const selectedItem = computed(() => lists.value.find(item => item.value === selected.value) ?? lists.value[0]);
const selectedLabel = computed(() => selectedItem.value?.label ?? t('mobile.section.sessions'));
const listAriaLabel = computed(() => {
  const count = selectedItem.value?.count;
  return count !== undefined ? `${t('workbench.workspaceView')}: ${t('mobile.listCount', { label: selectedLabel.value, count })}` : t('workbench.workspaceView');
});
const searchLabel = computed(() => t('workbench.viewSearch', { view: selectedLabel.value }));
function activeQuery() {
  if (selected.value === 'projects') return projectQuery;
  return section.value === 'tree' ? treeQuery : workspaceSessionQuery;
}
const searchQuery = computed({
  get: () => activeQuery().value,
  set: (value: string) => { activeQuery().value = value; },
});
const searchOpen = shallowRef(false);
const searchInput = useTemplateRef<{ $el?: HTMLElement }>('searchInput');
const searchToggle = useTemplateRef<{ $el?: HTMLElement }>('searchToggle');
const canSearch = computed(() => section.value === 'sessions' || section.value === 'projects' || section.value === 'tree');
function closeSearch() {
  searchOpen.value = false;
  searchQuery.value = '';
  void nextTick(() => searchToggle.value?.$el?.focus({ preventScroll: true }));
}
function toggleSearch() {
  if (searchOpen.value) {
    closeSearch();
    return;
  }
  searchOpen.value = true;
  void nextTick(() => {
    const el = searchInput.value?.$el;
    if (el instanceof HTMLInputElement) el.focus({ preventScroll: true });
    else el?.querySelector<HTMLInputElement>('input')?.focus({ preventScroll: true });
  });
}
watch(searchQuery, (value) => {
  if (value.trim() && canSearch.value) searchOpen.value = true;
}, { immediate: true });
watch(drawerOpen, (open) => {
  if (!open) {
    searchOpen.value = false;
    searchQuery.value = '';
  }
});
watch(canSearch, (allowed) => {
  if (!allowed) searchOpen.value = false;
});
</script>

<template>
  <PhoneInbox v-if="section === 'inbox'" class="drawer-scroll" />
  <div v-else-if="section === 'channels'" class="sessions drawer-scroll" data-focus-scroll>
    <ChannelsSection standalone />
  </div>
  <PhoneProjects v-else-if="selected === 'projects'" ref="projectList" class="sessions drawer-scroll" :query="projectQuery" @add="switcher?.showAddProject($event)" @renamed="projectQuery = ''" />
  <ProjectTree v-else-if="section === 'tree'" class="drawer-tree drawer-scroll" embedded />
  <div v-else class="sessions drawer-scroll" data-focus-scroll>
    <WorkspaceSessions v-for="group in drawerSections" :key="group.key" :focus="group.focus" :pinned="group.pinned" :rows="group.rows">
      <template #heading="{ node }">
        <span class="status-group-heading" :data-tone="statusToneOf(node)">
          <Pin v-if="statusToneOf(node) === 'pinned'" :size="11" class="status-group-pin" aria-hidden="true" />
          <span v-else class="status-group-dot" aria-hidden="true" />
          <span class="status-group-label vr-truncate">{{ node.label }}</span>
          <span v-if="node.count !== undefined" class="status-group-count" data-testid="tree-count">{{ node.count }}</span>
        </span>
      </template>
    </WorkspaceSessions>
    <p v-if="!drawerSections.length" class="empty" role="status">{{ t('common.noResults') }}</p>
  </div>
  <div class="drawer-dock">
    <div v-if="searchOpen && canSearch" class="floating-search vr-mobile-pill" data-testid="mobile-search-bar">
      <Search :size="16" class="search-icon" aria-hidden="true" />
      <UiInput ref="searchInput" v-model="searchQuery" class="query" type="search" :placeholder="t('common.search')" :aria-label="searchLabel" :data-testid="section === 'sessions' ? 'mobile-session-search' : 'tree-filter'" @keydown.esc.stop.prevent="closeSearch" />
      <VIconButton class="search-clear" :label="t('common.close')" data-testid="mobile-search-close" @click="closeSearch">
        <template #icon><X :size="16" aria-hidden="true" /></template>
      </VIconButton>
    </div>
    <div class="lists">
      <div class="drawer-nav-row vr-mobile-pill">
        <VButton
          ref="listTrigger"
          class="view-trigger"
          size="small"
          text
          severity="secondary"
          :aria-label="listAriaLabel"
          aria-haspopup="dialog"
          :aria-expanded="listSheetOpen"
          data-testid="mobile-list"
          @click="listSheetOpen = true"
        >
          <span class="view-trigger-main">
            <component :is="selectedItem.icon" v-if="selectedItem" :size="16" class="view-trigger-icon" aria-hidden="true" />
            <span class="view-trigger-label vr-truncate">{{ selectedLabel }}</span>
          </span>
          <ChevronDown class="view-trigger-chevron" :size="14" :stroke-width="2" aria-hidden="true" />
        </VButton>
        <WorkspaceSwitcher ref="switcher" in-drawer compact @added="projectQuery = ''; projectList?.expand($event)" />
        <SessionViewControls v-if="section === 'sessions'" workspace :projects="projects" />
      </div>
    </div>
    <div class="tools">
      <VButton v-if="selected === 'projects' && !team" class="create vr-mobile-cta-pill" data-testid="project-add" @click="switcher?.showAddProject()">
        <FolderPlus :size="16" aria-hidden="true" />
        <span class="create-label">{{ t('agents.project.add') }}</span>
      </VButton>
      <VButton v-else class="create vr-mobile-cta-pill" data-testid="mobile-new-session" @click="drawerOpen = false; startNewSession()">
        <SquarePen :size="16" aria-hidden="true" />
        <span class="create-label">{{ t('agents.newSession.action') }}</span>
      </VButton>
      <div class="glass-action-pill vr-mobile-pill">
        <VIconButton v-if="canSearch" ref="searchToggle" class="glass-pill-btn" :label="searchLabel" :aria-expanded="searchOpen" data-testid="mobile-search-toggle" @click="toggleSearch">
          <template #icon><Search :size="16" aria-hidden="true" /></template>
        </VIconButton>
        <VIconButton class="glass-pill-btn" :label="t('mobile.section.settings')" data-testid="mobile-nav-settings" @click="drawerOpen = false; openSettings()">
          <template #icon><Settings :size="16" aria-hidden="true" /></template>
        </VIconButton>
      </div>
    </div>
  </div>
  <PhoneSheet v-model="listSheetOpen" :label="t('workbench.workspaceView')" :title="t('workbench.workspaceView')" close-testid="mobile-list-close" data-testid="mobile-list-sheet" @after-hide="focusListTrigger">
    <nav class="list-sheet-menu" :aria-label="t('workbench.workspaceView')">
      <div v-for="item in lists" :key="item.value" class="list-sheet-row">
        <VRowButton :active="item.value === selected" :data-testid="`mobile-list-option-${item.value}`" @click="selectList(item.value); listSheetOpen = false">
          <template #leading><component :is="item.icon" :size="16" class="list-option-icon" aria-hidden="true" /></template>
          <span class="list-option-label vr-truncate">{{ item.label }}</span>
          <template #trailing>
            <span v-if="item.count !== undefined" class="list-option-count">{{ item.count }}</span>
            <Check v-if="item.value === selected" :size="16" class="list-option-check" aria-hidden="true" />
          </template>
        </VRowButton>
      </div>
    </nav>
  </PhoneSheet>
</template>

<style scoped>
.lists, .tools, .floating-search { -webkit-user-select: none; user-select: none; }
.drawer-dock {
  position: absolute;
  left: var(--vr-space-3);
  right: var(--vr-space-3);
  bottom: calc(var(--vr-space-3) + var(--vr-safe-bottom));
  z-index: 2;
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
  pointer-events: none;
}
.drawer-dock > * { pointer-events: auto; }
.lists {
  display: flex;
  flex: none;
  flex-direction: column;
  gap: 2px;
}
.drawer-nav-row {
  display: flex;
  align-items: center;
  gap: 2px;
  min-width: 0;
  min-height: var(--vr-size-touch);
  padding: 0 2px 0 var(--vr-space-2);
}
.lists :deep(.view-trigger.p-button) {
  flex: 0 1 auto;
  min-width: 0;
  min-height: var(--vr-size-touch);
  margin-inline-end: auto;
  padding: 0 var(--vr-space-2);
  justify-content: flex-start;
  border: 0;
  border-radius: 14px;
  background: transparent;
  box-shadow: none;
  -webkit-backdrop-filter: none;
  backdrop-filter: none;
  color: var(--vr-mobile-drawer-text);
  text-shadow: var(--vr-mobile-shadow-drawer-text);
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
  line-height: 1.2;
  gap: 6px;
}
.lists :deep(.view-trigger.p-button:not(:disabled):is(:hover, :active)) {
  background: color-mix(in srgb, var(--vr-mobile-drawer-text) 10%, transparent);
}
.lists :deep(.drawer-switcher) {
  border: 0;
  border-radius: var(--vr-radius-full);
  background: transparent;
  box-shadow: none;
  -webkit-backdrop-filter: none;
  backdrop-filter: none;
  text-shadow: var(--vr-mobile-shadow-drawer-text);
}
.lists :deep(.drawer-switcher:not(:disabled):is(:hover, :active)) {
  background: color-mix(in srgb, var(--vr-mobile-drawer-text) 10%, transparent);
}
.view-trigger-main {
  display: inline-flex;
  align-items: center;
  gap: var(--vr-space-2);
  min-width: 0;
}
.view-trigger-icon { flex: none; color: var(--vr-mobile-drawer-text); }
.view-trigger-label { color: var(--vr-mobile-drawer-text); }
.view-trigger-chevron { flex: none; color: color-mix(in srgb, var(--vr-mobile-drawer-text) 72%, transparent); }
.list-sheet-menu { display: flex; flex-direction: column; gap: 2px; padding-top: var(--vr-space-1); }
.list-option-icon { flex: none; color: var(--vr-color-text-muted); }
.list-option-label { display: block; }
.list-option-count { flex: none; font-size: var(--vr-font-size-xs); font-weight: 500; color: var(--vr-color-text-muted); font-variant-numeric: tabular-nums; }
.list-option-check { flex: none; margin-inline-start: var(--vr-space-2); color: var(--vr-color-text); }
.lists :deep(.filters-trigger.p-button) {
  flex: none;
  width: var(--vr-size-touch);
  height: var(--vr-size-touch);
  min-width: var(--vr-size-touch);
  min-height: var(--vr-size-touch);
  padding: 0;
  border-radius: var(--vr-radius-full);
  background: transparent;
  border: 0;
  box-shadow: none;
  -webkit-backdrop-filter: none;
  backdrop-filter: none;
  color: var(--vr-mobile-drawer-text);
}
.lists :deep(.filters-trigger.p-button:not(:disabled):is(:hover, :active)) {
  background: color-mix(in srgb, var(--vr-mobile-drawer-text) 10%, transparent);
}
.lists :deep(.filter-content svg) { width: 16px; height: 16px; }
.lists :deep(.filter-dot) { inset-block-start: 8px; inset-inline-end: 9px; background: var(--vr-mobile-cta-bg); }
.floating-search {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  min-height: var(--vr-size-touch);
  padding: 0 var(--vr-space-1) 0 var(--vr-space-3);
}
.search-icon { flex: none; color: color-mix(in srgb, var(--vr-mobile-drawer-text) 78%, transparent); }
.floating-search .query {
  min-width: 0;
  flex: 1;
  font: 400 max(16px, 1rem)/1.4 var(--vr-font-family);
  color: var(--vr-mobile-drawer-text);
  background: transparent;
  border: 0;
  box-shadow: none;
  -webkit-user-select: text;
  user-select: text;
}
.floating-search:focus-within { outline: 2px solid var(--vr-color-focus); outline-offset: 1px; }
.search-clear {
  flex: none;
  width: var(--vr-size-touch);
  height: var(--vr-size-touch);
  color: var(--vr-mobile-drawer-text);
}
.tools {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--vr-space-2);
}
.tools :deep(.create.p-button) {
  flex: 0 1 auto;
  min-width: 0;
  min-height: var(--vr-size-touch);
  padding: 0 12px;
  gap: 6px;
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
  line-height: 1.2;
  white-space: nowrap;
}
.create-label { overflow: hidden; text-overflow: ellipsis; }
.glass-action-pill {
  flex: none;
  display: inline-flex;
  align-items: center;
  min-height: var(--vr-size-touch);
  padding: 0 2px;
}
.glass-pill-btn {
  flex: none;
  width: var(--vr-size-touch);
  height: var(--vr-size-touch);
  border: 0;
  background: transparent;
  box-shadow: none;
  border-radius: var(--vr-radius-full);
  color: var(--vr-mobile-drawer-text);
}
.drawer-scroll {
  padding-bottom: calc(144px + var(--vr-safe-bottom));
  text-shadow: var(--vr-mobile-shadow-drawer-text);
  -webkit-mask-image: linear-gradient(to bottom, var(--vr-color-text) 0%, var(--vr-color-text) 74%, transparent 96%);
  mask-image: linear-gradient(to bottom, var(--vr-color-text) 0%, var(--vr-color-text) 74%, transparent 96%);
}
.sessions {
  flex: 1;
  min-height: 0;
  overflow: auto;
  overscroll-behavior: contain;
  scrollbar-width: none;
}
.empty { text-align: center; color: color-mix(in srgb, var(--vr-mobile-drawer-text) 72%, transparent); }
.sessions :deep(.guide),
.drawer-tree :deep(.guide) { display: none; }
.sessions :deep(:is(.node, .toggle, .row-button)),
.drawer-tree :deep(:is(.node, .toggle)) {
  border-radius: 14px;
  color: var(--vr-mobile-drawer-text);
}
.sessions :deep(.node:hover),
.sessions :deep(.row-button:hover),
.drawer-tree :deep(.node:hover) {
  background: color-mix(in srgb, var(--vr-mobile-drawer-text) 8%, transparent);
}
.sessions :deep(.node[data-selected='true']),
.drawer-tree :deep(.node[data-selected='true']) {
  background: color-mix(in srgb, var(--vr-mobile-drawer-text) 12%, transparent);
  box-shadow: none;
}
.sessions :deep(.row-button[data-active='true']) {
  background: color-mix(in srgb, var(--vr-mobile-drawer-text) 12%, transparent);
}
.sessions :deep(.session .more) { pointer-events: auto; top: 50%; background: transparent; transform: translateY(-50%); }
.sessions :deep(.group-heading) {
  height: 26px;
  padding: 4px var(--vr-space-2) 2px;
}
.status-group-heading {
  display: flex;
  flex: 1;
  align-items: center;
  gap: 6px;
  min-width: 0;
  color: color-mix(in srgb, var(--vr-mobile-drawer-text) 68%, transparent);
  font-size: var(--vr-font-size-xs);
  font-weight: 600;
  line-height: 1;
  -webkit-user-select: none;
  user-select: none;
}
.status-group-pin { flex: none; color: color-mix(in srgb, var(--vr-mobile-drawer-text) 68%, transparent); }
.status-group-dot {
  flex: none;
  width: 7px;
  height: 7px;
  border-radius: 50%;
  box-sizing: border-box;
  background: var(--vr-status-idle);
}
.status-group-heading[data-tone='replies'] .status-group-dot { background: var(--vr-status-feedback); }
.status-group-heading[data-tone='running'] .status-group-dot { background: var(--vr-status-running); }
.status-group-heading[data-tone='idle'] .status-group-dot { background: transparent; border: 1.5px solid var(--vr-status-idle); }
.status-group-heading[data-tone='closed'] .status-group-dot { background: var(--vr-status-ended); }
.status-group-heading[data-tone='archived'] .status-group-dot { background: var(--vr-status-stopped); }
.status-group-label { flex: none; max-width: 70%; }
.status-group-count {
  flex: none;
  margin-inline-start: auto;
  font-variant-numeric: tabular-nums;
  color: color-mix(in srgb, var(--vr-mobile-drawer-text) 62%, transparent);
}
.drawer-tree :deep(.scroll) {
  padding-inline: 0;
  padding-bottom: calc(144px + var(--vr-safe-bottom));
  scrollbar-width: none;
}
.drawer-tree :deep(.node[data-kind='mr'] > .toggle:has(.meta)) { padding-block: 8px; }
</style>
