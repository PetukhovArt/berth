<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch, type Component } from 'vue';
import { BookOpen, LayoutPanelLeft, PanelLeftClose, PanelLeftOpen, Settings, Ticket } from '../../../shared/ui/icons';
import { useConnectors } from '../../../shared/api/connectors/api';
import { useForgeInbox } from '../../../entities/merge-request';
import { shortcutLabel } from '../../../shared/lib/commands/keymap';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { leaveSettings, navigate, view } from '../../../shared/model/nav';
import { requestSidebarSearch, sidebarCollapsed, sidebarSearchRequests, toggleSidebar } from '../../../shared/model/sidebar';
import FocusSidebar from './FocusSidebar.vue';
import { ConnectorErrors, treeTab, useWorkTree } from '../../../features/work-tree';
import { tabIcons } from '../model/tabIcons';
import { tabBadgeSeverity } from '../model/tabBadge';
import { VButton, VListbox, VNavIconButton, vTooltip } from '../../../shared/ui/kit';
import { isDesktop } from '../../../bridge';

const { t } = useI18n();
const sidebarEl = ref<HTMLElement | null>(null);

const MIN_WIDTH = 180;
const DEFAULT_WIDTH = 300;
const RAIL_WIDTH = 48;
const KEY_STEP = 16;
const WIDTH_KEY = 'berth.sidebar.tree.width';
const EXPLORER_WIDTH_KEY = 'berth.agents.a.width';

const viewportWidth = ref(window.innerWidth);
const maxWidth = computed(() => Math.max(MIN_WIDTH, Math.floor(viewportWidth.value / 2)));

function onWindowResize() {
  viewportWidth.value = window.innerWidth;
}

function clampWidth(value: number) {
  return Math.min(maxWidth.value, Math.max(MIN_WIDTH, Math.round(value)));
}

function readWidth() {
  const stored = Number(localStorage.getItem(WIDTH_KEY) ?? localStorage.getItem(EXPLORER_WIDTH_KEY));
  return Number.isFinite(stored) && stored > 0 ? clampWidth(stored) : DEFAULT_WIDTH;
}

const width = ref(readWidth());
const collapsed = sidebarCollapsed;
const dragging = ref(false);
const currentWidth = computed(() => (collapsed.value ? RAIL_WIDTH : Math.min(width.value, maxWidth.value)));
const collapseLabel = computed(() => (collapsed.value ? t('shell.expand') : t('shell.collapse')));

watch(width, (value) => localStorage.setItem(WIDTH_KEY, String(value)));

watch(sidebarSearchRequests, async () => {
  if (!collapsed.value) return;
  collapsed.value = false;
  await nextTick();
  requestSidebarSearch();
});

function shortcutTitle(label: string, actionId: string) {
  const shortcut = shortcutLabel(actionId);
  return shortcut ? `${label} (${shortcut})` : label;
}

function startResize(event: PointerEvent) {
  if (event.button !== 0 || !(event.currentTarget instanceof HTMLElement)) return;
  event.preventDefault();
  event.currentTarget.setPointerCapture(event.pointerId);
  dragging.value = true;
}

function moveResize(event: PointerEvent) {
  if (!dragging.value || !sidebarEl.value) return;
  const edge = event.clientX - sidebarEl.value.getBoundingClientRect().left;
  collapsed.value = edge < MIN_WIDTH;
  if (!collapsed.value) width.value = clampWidth(edge);
}

function endResize() {
  dragging.value = false;
}

function onHandleKey(event: KeyboardEvent) {
  const step = event.key === 'ArrowLeft' ? -KEY_STEP : event.key === 'ArrowRight' ? KEY_STEP : 0;
  if (!step) return;
  event.preventDefault();
  if (collapsed.value) {
    collapsed.value = step < 0;
    return;
  }
  const next = currentWidth.value + step;
  if (next < MIN_WIDTH) collapsed.value = true;
  else width.value = clampWidth(next);
}

const { connectors, list: listConnectors } = useConnectors();
const { startPolling } = useForgeInbox();
const { tabs: workTabs, activeTab } = useWorkTree();

const hasForge = computed(() => connectors.value.some((c) => c.kind === 'github' || c.kind === 'gitlab'));
const hasJira = computed(() => connectors.value.some((c) => c.kind === 'jira'));
const hasConfluence = computed(() => connectors.value.some((c) => c.kind === 'confluence'));

type NavItem = { kind: 'agents' | 'jira' | 'confluence'; label: string; icon: Component; testId: string };

const navItems = computed<NavItem[]>(() => {
  const items: NavItem[] = [
    { kind: 'agents', label: t('shell.nav.agents'), icon: LayoutPanelLeft, testId: 'open-agents' },
  ];
  if (hasJira.value) items.push({ kind: 'jira', label: t('shell.nav.jira'), icon: Ticket, testId: 'nav-jira' });
  if (hasConfluence.value) items.push({ kind: 'confluence', label: t('shell.nav.confluence'), icon: BookOpen, testId: 'nav-confluence' });
  return items;
});

const navOptions = computed(() => shownNav.value.map((item) => ({ value: item.kind, label: item.label })));
const navSelected = computed(() => (navItems.value.some((item) => item.kind === view.value.kind) ? view.value.kind : null));

function selectNav(kind: string | string[] | null) {
  const item = navItems.value.find((candidate) => candidate.kind === kind);
  if (item) void navigate({ kind: item.kind });
}

const shownNav = computed(() => navItems.value.filter((item) => item.kind !== 'agents'));
const showNav = computed(() => shownNav.value.length > 0);

function openRailTab(id: (typeof workTabs.value)[number]['id']) {
  treeTab.value = id;
  collapsed.value = false;
  if (view.value.kind !== 'agents') void navigate({ kind: 'agents' });
}

function toggleSettings() {
  void (view.value.kind === 'settings' ? leaveSettings() : navigate({ kind: 'settings' }));
}

let stopPolling: (() => void) | undefined;
watch(hasForge, (on) => {
  stopPolling?.();
  stopPolling = on ? startPolling() : undefined;
}, { immediate: true });

onMounted(() => {
  void listConnectors();
  window.addEventListener('resize', onWindowResize);
});
onUnmounted(() => {
  stopPolling?.();
  window.removeEventListener('resize', onWindowResize);
});
</script>

<template>
  <nav
    ref="sidebarEl"
    class="sidebar"
    :class="{ collapsed, dragging }"
    :style="{ width: `${currentWidth}px` }"
    :aria-label="t('shell.nav.label')"
    data-testid="sidebar"
    :data-collapsed="collapsed"
  >
    <slot name="head" />
    <div v-if="collapsed" class="top">
      <VNavIconButton
        v-for="tab in workTabs"
        :key="tab.id"
        v-tooltip.right="tab.count ? `${tab.label} · ${tab.title}` : tab.label"
        :active="view.kind === 'agents' && activeTab === tab.id"
        :label="tab.count ? `${tab.label} · ${tab.title}` : tab.label"
        :count="tab.count"
        :tone="tabBadgeSeverity(tab.tone)"
        :data-testid="`rail-tab-${tab.id}`"
        @click="openRailTab(tab.id)"
      >
        <component :is="tabIcons[tab.id]" :size="16" />
      </VNavIconButton>
    </div>

    <div v-if="!collapsed" class="sections">
      <FocusSidebar @settings="toggleSettings" />
    </div>

    <div v-if="showNav" class="primary">
      <template v-if="collapsed">
        <VNavIconButton
          v-for="item in shownNav"
          :key="item.kind"
          v-tooltip.right="item.label"
          :active="view.kind === item.kind"
          :label="item.label"
          :data-testid="item.testId"
          @click="navigate({ kind: item.kind })"
        >
          <component :is="item.icon" :size="16" />
        </VNavIconButton>
      </template>
      <VListbox v-else flat :model-value="navSelected" :options="navOptions" :label="t('shell.nav.label')" @update:model-value="selectNav">
        <template #option="{ option }">
          <component :is="navItems.find((item) => item.kind === option.value)?.icon" :size="16" />
          <span :data-testid="navItems.find((item) => item.kind === option.value)?.testId">{{ option.label }}</span>
        </template>
      </VListbox>
    </div>

    <footer>
      <VButton
        v-if="collapsed"
        v-tooltip="shortcutTitle(t('shell.settings'), 'nav.settings')"
        class="icon footer-action"
        :label="collapsed ? undefined : t('shell.settings')"
        text
        severity="secondary"
        size="small"
        :data-active="view.kind === 'settings'"
        :aria-label="t('shell.settings')"
        data-testid="open-settings"
        @click="toggleSettings"
      >
        <template v-if="collapsed" #icon><Settings :size="16" /></template>
      </VButton>
      <ConnectorErrors v-if="!isDesktop" />
      <slot name="console" />
      <VButton
        v-tooltip="shortcutTitle(collapseLabel, 'sidebar.toggle')"
        class="icon"
        text
        severity="secondary"
        size="small"
        :aria-label="collapseLabel"
        :aria-expanded="!collapsed"
        data-testid="sidebar-collapse"
        @click="toggleSidebar"
      >
        <template #icon>
          <PanelLeftOpen v-if="collapsed" :size="16" />
          <PanelLeftClose v-else :size="16" />
        </template>
      </VButton>
    </footer>

    <div
      class="resize-handle"
      role="separator"
      aria-orientation="vertical"
      :aria-label="t('shell.resize')"
      tabindex="0"
      :aria-valuenow="currentWidth"
      :aria-valuemin="RAIL_WIDTH"
      :aria-valuemax="maxWidth"
      data-testid="sidebar-resize-handle"
      @pointerdown="startResize"
      @pointermove="moveResize"
      @pointerup="endResize"
      @pointercancel="endResize"
      @keydown="onHandleKey"
    />
  </nav>
</template>

<style scoped>
.sidebar {
  position: relative;
  display: flex;
  flex: none;
  flex-direction: column;
  box-sizing: border-box;
  min-height: 0;
  min-width: 0;
  padding: var(--vr-space-2) var(--vr-space-2) 0;
  overflow: hidden;
  color: var(--vr-color-text);
  transition: width var(--vr-motion-base) ease;
}

.sidebar.dragging {
  transition: none;
  user-select: none;
}

.top {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: var(--vr-space-1);
  margin-bottom: var(--vr-space-2);
}

.rail-divider {
  flex: none;
  width: 20px;
  height: 1px;
  margin: var(--vr-space-1) 0;
  background: var(--vr-color-border);
}


.collapsed .primary {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-1);
}

.collapsed footer {
  flex-direction: column;
  margin-top: auto;
  padding: var(--vr-space-3) 0;
}

.resize-handle {
  position: absolute;
  top: 0;
  right: 0;
  bottom: 0;
  z-index: 2;
  width: 6px;
  cursor: col-resize;
  touch-action: none;
}

.resize-handle::after {
  content: '';
  position: absolute;
  top: 0;
  right: 0;
  bottom: 0;
  width: 2px;
  background: transparent;
  transition: background var(--vr-motion-fast) ease;
}

.resize-handle:hover::after,
.resize-handle:focus-visible::after,
.dragging .resize-handle::after {
  background: var(--vr-color-accent);
}

.resize-handle:focus-visible {
  outline: none;
}

.sections {
  display: flex;
  flex: 1;
  flex-direction: column;
  min-height: 0;
  margin: var(--vr-space-2) calc(-1 * var(--vr-space-1)) 0;
  overflow: hidden;
}

.icon.lang {
  width: auto;
  min-width: 28px;
  padding-inline: var(--vr-space-2);
  font-size: var(--vr-font-size-2xs);
  font-weight: 600;
}

footer {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-1);
  padding: var(--vr-space-3) var(--vr-space-1);
}

.sidebar:not(.collapsed) .footer-action { width: auto; min-width: 0; padding-inline: var(--vr-space-1); }
.sidebar:not(.collapsed) footer { flex-wrap: nowrap; border-top: 1px solid var(--vr-color-border); }
.sidebar:not(.collapsed) [data-testid='sidebar-collapse'] { margin-inline-start: auto; }

.icon {
  flex: none;
  width: 28px;
  height: 28px;
}

.icon[data-active='true'] {
  background: var(--vr-color-nav-hover);
}
</style>
