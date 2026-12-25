<script setup lang="ts">
import { computed, nextTick, useTemplateRef, watch } from 'vue';
import { NavNotices, useChannelUnread } from '../../../entities/session';
import { InboxReturn, InboxSection, inboxSelecting, setInboxSelecting, toggleInboxSelecting, useInbox, useInboxSidebarContext, useInboxSummary } from '../../../features/attention';
import { ChannelsSection } from '../../../features/channels';
import { startNewSession } from '../../../features/new-session';
import { activeSessionView, activeSessionViewId, sessionFiltersActive, sessionQuickFilters, treeQuery, treeTab, useWorkTree, workspaceSessionLayout, type TreeTab } from '../../../features/work-tree';
import { shortcutLabel } from '../../../shared/lib/commands/keymap';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { navigate, view } from '../../../shared/model/nav';
import { sidebarCollapsed, sidebarLocalPage as local, sidebarSearchRequests, type SidebarLocalPage } from '../../../shared/model/sidebar';
import { CircleQuestionMark, Hash, Hourglass, Inbox, List, ListTodo, MessageSquare, Plus, Search, Settings, ShieldAlert, TriangleAlert } from '../../../shared/ui/icons';
import { VNavIconButton, VSelectButton, vTooltip, VIconButton } from '../../../shared/ui/kit';
import { tabBadgeSeverity } from '../model/tabBadge';
import { tabIcons } from '../model/tabIcons';
import ProjectTree from './ProjectTree.vue';
import SessionViewControls from './SessionViewControls.vue';
import WorkspaceSessions from './WorkspaceSessions.vue';

const emit = defineEmits<{ settings: [] }>();
const { berth, tabs, activeTab, workspaceCounts, pinnedRows } = useWorkTree();
const { t, formatNumber } = useI18n();
const inbox = useInboxSummary();
const { items: inboxItems } = useInbox();
const { unread } = useChannelUnread();
const channelCount = computed(() => unread.value.reduce((count, channel) => count + channel.unread, 0));
const inboxAppearance = {
  approval: { icon: ShieldAlert, severity: 'warn' },
  answer: { icon: CircleQuestionMark, severity: 'warn' },
  failure: { icon: TriangleAlert, severity: 'danger' },
  limit: { icon: Hourglass, severity: 'warn' },
  reply: { icon: MessageSquare, severity: 'secondary' },
} as const;
const inboxPriority = computed(() => {
  const reason = inbox.value.reasons[0];
  return reason ? { ...inboxAppearance[reason.kind], kind: reason.kind, label: t(`attention.inbox.summary.${reason.kind}`) } : null;
});
const inboxChips = computed(() => inbox.value.reasons.map(({ kind, count }) => ({
  ...inboxAppearance[kind],
  kind,
  count,
  label: t(`attention.inbox.summary.${kind}`),
})));
const inboxHint = computed(() => [
  t('attention.inbox.title'),
  ...(inbox.value.total ? [formatNumber(inbox.value.total), ...inbox.value.reasons.map(({ kind, count }) => `${t(`attention.inbox.summary.${kind}`)}: ${formatNumber(count)}`)] : [t('attention.inbox.nothing')]),
].join(' · '));
const forgeTabs = computed(() => tabs.value.filter(tab => tab.id !== 'sessions' && tab.id !== 'all'));
type SidebarPage = SidebarLocalPage | Exclude<TreeTab, 'sessions' | 'all'>;
const page = computed<SidebarPage>(() => activeTab.value === 'sessions' || activeTab.value === 'all' ? local.value : activeTab.value);
const detail = useTemplateRef<InstanceType<typeof ProjectTree>>('detail');
const filters = useTemplateRef<InstanceType<typeof SessionViewControls>>('filters');
const inboxSection = useTemplateRef<InstanceType<typeof InboxSection>>('inboxSection');
const inboxTotalLabel = computed(() => inbox.value.reasons.map(({ kind, count }) => `${t(`attention.inbox.summary.${kind}`)}: ${formatNumber(count)}`).join(' · '));
function onFocusKeydown(event: KeyboardEvent) {
  if (page.value !== 'inbox') return;
  if (!(event.target instanceof Element) || !event.target.closest('[data-testid="inbox-select-toggle"]')) return;
  inboxSection.value?.handleKeydown(event);
}
const nav = computed(() => {
  const forge = (key: 'mrs' | 'reviews') => {
    const tab = forgeTabs.value.find(item => item.id === key);
    const label = tab?.label ?? t(key === 'mrs' ? 'workbench.tabMrs' : 'workbench.tabReviews');
    return { key, label, icon: tabIcons[key], badge: tab?.count, severity: tabBadgeSeverity(tab?.tone ?? 'muted'), title: tab?.count ? `${label} · ${tab.title}` : label } as const;
  };
  const settings = t('shell.settings');
  const settingsShortcut = shortcutLabel('nav.settings');
  const channels = t('attention.channels.title');
  return [
    { key: 'inbox', label: t('attention.inbox.title'), icon: Inbox, badge: inbox.value.total, severity: inboxPriority.value?.severity, title: inboxHint.value },
    { key: 'all', label: t('workbench.focus.all'), icon: List, title: compactSessions.value ? t('workbench.focus.all') : `${t('workbench.focus.all')} · ${t('workbench.sessionCount', { count: allCount.value })}` },
    { key: 'channels', label: channels, icon: Hash, badge: channelCount.value, title: channelCount.value ? t('attention.channels.unreadTitle', { count: channelCount.value }) : channels },
    forge('mrs'),
    forge('reviews'),
    { key: 'settings', label: settings, icon: Settings, title: settingsShortcut ? `${settings} · ${settingsShortcut}` : settings },
  ] as const;
});
const shownNav = computed(() => sidebarCollapsed.value ? nav.value.filter(({ key }) => key === 'inbox' || key === 'channels') : nav.value);
const heading = computed(() => nav.value.find(item => item.key === page.value)?.label ?? forgeTabs.value.find(tab => tab.id === page.value)?.label ?? '');
const viewHeading = computed(() => activeSessionView.value.name || t(activeSessionView.value.id === 'projects' ? 'workbench.sessionView.byProject' : activeSessionView.value.id === 'active' ? 'workbench.sessionView.active' : 'workbench.sessionView.recent'));
const compactSessions = computed(() => !activeSessionView.value.name && (activeSessionView.value.id === 'recent' || (activeSessionView.value.group === 'layout' && workspaceSessionLayout.value === 'recent')) && !treeQuery.value.trim() && !sessionFiltersActive.value);
const layoutChoice = computed<'recent' | 'tree'>(() => activeSessionView.value.group === 'worktree' ? 'tree' : activeSessionView.value.group === 'layout' ? workspaceSessionLayout.value : 'recent');
const layoutOptions = computed(() => [{ value: 'recent', label: t('workbench.sessionView.recent') }, { value: 'tree', label: t('workbench.sessionView.byProject') }]);
function setLayout(value: string | string[] | null) {
  if (value !== 'recent' && value !== 'tree') return;
  if (activeSessionView.value.group === 'layout') workspaceSessionLayout.value = value;
  else activeSessionViewId.value = value === 'tree' ? 'projects' : 'recent';
}
const root = useTemplateRef<HTMLElement>('root');
type Position = { top: number; anchor?: { id: string; offset: number } };
const scrolls = new Map<SidebarPage, Position>();
const scrollBody = () => root.value?.querySelector<HTMLElement>('[data-focus-scroll]');
function capturePosition(): Position | undefined {
  const box = scrollBody();
  if (!box) return;
  const edge = box.getBoundingClientRect().top + box.clientTop;
  const row = Array.from(box.querySelectorAll<HTMLElement>('[data-row-id]')).find(el => { const rect = el.getBoundingClientRect(); return rect.bottom > edge && rect.top < edge + box.clientHeight; });
  return { top: box.scrollTop, anchor: row?.dataset.rowId ? { id: row.dataset.rowId, offset: row.getBoundingClientRect().top - edge } : undefined };
}
function restorePosition(position?: Position) {
  const box = scrollBody();
  if (!box) return;
  const anchor = position?.anchor;
  const row = anchor && box.querySelector<HTMLElement>(`[data-row-id="${CSS.escape(anchor.id)}"]`);
  if (anchor && row) box.scrollTop += row.getBoundingClientRect().top - box.getBoundingClientRect().top - box.clientTop - anchor.offset;
  else box.scrollTop = position?.top ?? 0;
}
const projectOptions = computed(() => [...(berth?.entities.value.projects.values() ?? [])]);
const allCount = computed(() => workspaceCounts.value.shown === workspaceCounts.value.total ? String(workspaceCounts.value.shown) : `${workspaceCounts.value.shown}/${workspaceCounts.value.total}`);
function openPage(target: SidebarPage) {
  if (target === 'mrs' || target === 'reviews' || target === 'tasks') { local.value = 'all'; treeTab.value = target; }
  else { local.value = target; treeTab.value = 'sessions'; }
}
function select(target: SidebarPage | 'settings') {
  if (target === 'settings') emit('settings');
  else {
    openPage(target);
    sidebarCollapsed.value = false;
    if (view.value.kind !== 'agents') void navigate({ kind: 'agents' });
  }
}
function focusTab() { root.value?.querySelector<HTMLElement>('[aria-current="page"]')?.focus({ preventScroll: true }); }
watch(page, (next, old) => {
  if (old === 'inbox' && next !== 'inbox') setInboxSelecting(false);
  const position = capturePosition();
  if (position) scrolls.set(old, position);
  void nextTick(() => { if (next === page.value) restorePosition(scrolls.get(next)); });
});
useInboxSidebarContext(() => {
  const target = page.value;
  const query = treeQuery.value, layout = workspaceSessionLayout.value, savedView = activeSessionViewId.value, filters = sessionQuickFilters.value;
  const position = capturePosition();
  return () => {
    openPage(target);
    treeQuery.value = query;
    workspaceSessionLayout.value = layout;
    activeSessionViewId.value = savedView;
    sessionQuickFilters.value = filters;
    void nextTick(() => restorePosition(position));
  };
});
watch(sidebarSearchRequests, async () => {
  if (!forgeTabs.value.some(tab => tab.id === page.value)) openPage('all');
  await nextTick();
  if (page.value === 'all') filters.value?.focusSearch();
  else detail.value?.focusFilter();
});
</script>

<template>
  <div ref="root" class="focus" :class="{ collapsed: sidebarCollapsed }" data-testid="focus-sidebar" @keydown="onFocusKeydown">
    <div class="rail" role="group" :aria-label="t('shell.nav.label')" data-testid="focus-icon-strip">
      <VNavIconButton
        v-for="item in shownNav"
        :key="item.key"
        v-tooltip="item.title"
        class="nav-icon"
        :label="item.title"
        :active="view.kind === 'settings' ? item.key === 'settings' : item.key === page && view.kind === 'agents'"
        :count="'badge' in item ? item.badge : undefined"
        :tone="'severity' in item ? item.severity : undefined"
        :data-testid="item.key === 'settings' ? 'open-settings' : `focus-${item.key}`"
        :data-priority="item.key === 'inbox' ? inboxPriority?.kind : undefined"
        :data-destination="item.key"
        @click="select(item.key)"
      >
        <component :is="item.icon" :size="16" />
      </VNavIconButton>
    </div>
    <template v-if="!sidebarCollapsed">
    <NavNotices />
    <InboxReturn />
    <div v-if="page !== 'channels' && page !== 'all'" class="heading" data-testid="focus-heading">
      <h2>{{ heading }}</h2>
      <div v-if="page === 'inbox' && inboxChips.length" class="inbox-chips" data-testid="focus-inbox-reason">
        <span
          v-for="chip in inboxChips"
          :key="chip.kind"
          v-tooltip="`${chip.label}: ${formatNumber(chip.count)}`"
          class="inbox-chip inbox-chip-detail"
          :data-tone="chip.severity"
          :data-reason="chip.kind"
          :aria-label="`${chip.label}: ${formatNumber(chip.count)}`"
        >
          <component :is="chip.icon" :size="12" aria-hidden="true" />
          <span class="chip-count">{{ formatNumber(chip.count) }}</span>
        </span>
        <span
          v-tooltip="inboxTotalLabel"
          class="inbox-chip inbox-chip-total"
          :data-tone="inboxPriority?.severity"
          :aria-label="inboxTotalLabel"
        >
          <span class="chip-count">{{ formatNumber(inbox.total) }}</span>
        </span>
      </div>
      <VIconButton
        v-if="page === 'inbox' && inboxItems.length"
        class="heading-action"
        :class="{ active: inboxSelecting }"
        :label="inboxSelecting ? t('attention.inbox.exitSelect') : t('attention.inbox.select')"
        :aria-pressed="inboxSelecting"
        data-testid="inbox-select-toggle"
        @click="toggleInboxSelecting()"
      >
        <template #icon><ListTodo :size="14" /></template>
      </VIconButton>
      <VIconButton v-else-if="page !== 'inbox'" class="heading-action" :label="t('workbench.viewSearch', { view: heading })" data-testid="focus-collection-filter" @click="detail?.focusFilter()"><template #icon><Search :size="14" /></template></VIconButton>
    </div>
    <template v-if="page === 'all'">
      <div class="all-toolbar" role="group" :aria-label="t('workbench.focus.all')" data-testid="focus-session-tools">
        <VSelectButton v-if="!activeSessionView.name && (activeSessionView.id === 'recent' || activeSessionView.id === 'projects' || activeSessionView.group === 'layout')" class="layout" :model-value="layoutChoice" :options="layoutOptions" :label="t('workbench.sessionView.layoutLabel')" data-testid="focus-layout" @update:model-value="setLayout" />
        <h2 v-else class="view-heading" data-testid="focus-view-heading">{{ viewHeading }}</h2>
        <div class="session-actions" data-testid="focus-session-actions">
          <SessionViewControls ref="filters" :projects="projectOptions" workspace />
          <VIconButton :label="t('agents.newSession.action')" data-testid="focus-new" @click="startNewSession"><template #icon><Plus :size="16" /></template></VIconButton>
        </div>
      </div>
      <div class="scroll" data-focus-scroll><WorkspaceSessions :focus="compactSessions" /></div>
    </template>
    <div v-else-if="page === 'inbox'" class="scroll" data-focus-scroll>
      <InboxSection ref="inboxSection" pinned standalone @focus-search="focusTab()" />
      <WorkspaceSessions v-if="pinnedRows.length" focus pinned />
    </div>
    <div v-else-if="page === 'channels'" class="scroll" data-focus-scroll><ChannelsSection standalone /></div>
    <ProjectTree v-else ref="detail" embedded />
    </template>
  </div>
</template>

<style scoped>
.focus { container: focus-sidebar / inline-size; display: flex; flex: 1; min-height: 0; min-width: 0; flex-direction: column; padding: 0 var(--vr-space-1); font-size: var(--vr-font-size-label); }
.rail { display: grid; grid-template-columns: repeat(6, minmax(0, 50px)); justify-content: start; align-items: center; flex: none; gap: var(--vr-space-1); padding-block: var(--vr-space-1); border-block-end: 1px solid var(--vr-color-border); }
.collapsed .rail { display: flex; flex-direction: column; border-block-end: 0; gap: var(--vr-space-1); }
@container focus-sidebar (max-width: 260px) { .rail { grid-template-columns: repeat(6, minmax(0, 36px)); } }
@container focus-sidebar (max-width: 205px) { .rail { gap: 0; } }
@container focus-sidebar (min-width: 225px) {
  .nav-icon[data-destination='settings']::before { content: ''; position: absolute; inset: var(--vr-space-1) auto var(--vr-space-1) calc(-1 * var(--vr-space-1) / 2); border-inline-start: 1px solid var(--vr-color-border); }
}
.all-toolbar { display: flex; flex: none; align-items: center; gap: var(--vr-space-1); padding-block: var(--vr-space-1); }
.view-heading { margin: 0; flex: 1; min-width: 0; padding-inline-start: var(--vr-space-2); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: var(--vr-font-size-label); font-weight: 600; line-height: 1.2; }
.session-actions { display: flex; flex: none; align-items: center; gap: var(--vr-space-1); margin-inline-start: auto; }
.layout { flex: 1; min-width: 0; }
.layout :deep(button) { padding-inline: var(--vr-space-1); overflow: hidden; text-overflow: ellipsis; }
.scroll { min-height: 0; flex: 1; overflow: auto; overscroll-behavior: contain; }
.heading { display: flex; flex: none; align-items: center; gap: var(--vr-space-2); min-height: var(--vr-row-min); padding-inline: var(--vr-space-2) var(--vr-space-1); }
.heading h2 { margin: 0; flex: none; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: var(--vr-font-size-label); font-weight: 600; line-height: 1.2; }
.heading-action { margin-inline-start: auto; flex: none; }
.heading-action.active { color: var(--vr-color-accent); background: var(--vr-color-nav-active); }
.inbox-chips { display: inline-flex; flex: 0 1 auto; align-items: center; gap: var(--vr-space-1); min-width: 0; }
.inbox-chip { display: inline-flex; flex: none; align-items: center; gap: 3px; height: 20px; padding-inline: 6px; border: 1px solid var(--vr-color-border); border-radius: var(--vr-radius-full); background: var(--vr-color-surface-muted); color: var(--vr-color-text-muted); font-size: var(--vr-font-size-2xs); font-weight: 500; font-variant-numeric: tabular-nums; line-height: 1; white-space: nowrap; }
.inbox-chip-total { display: none; }
.inbox-chip svg { flex: none; }
.inbox-chip[data-tone='warn'] { color: var(--vr-status-feedback); border-color: color-mix(in srgb, var(--vr-status-feedback) 35%, transparent); background: color-mix(in srgb, var(--vr-status-feedback) 10%, transparent); }
.inbox-chip[data-tone='danger'] { color: var(--vr-color-danger); border-color: color-mix(in srgb, var(--vr-color-danger) 35%, transparent); background: color-mix(in srgb, var(--vr-color-danger) 10%, transparent); }
@container focus-sidebar (max-width: 295px) {
  .inbox-chip-detail { display: none; }
  .inbox-chip-total { display: inline-flex; }
}
</style>
