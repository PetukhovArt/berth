<script setup lang="ts">
import 'dockview-vue/dist/styles/dockview.css';
import { computed, onBeforeUnmount, shallowRef, useSlots, useTemplateRef } from 'vue';
import { DockviewVue, themeLight, type DockviewApi, type DockviewPanelApi, type DockviewReadyEvent } from 'dockview-vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { useDock } from '../../../shared/model/dock';
import { dockAnnouncement } from '../../../shared/model/dockMoves';
import { useIsPhone } from '../../../shared/ui/kit';
import { useSettings } from '../../../shared/config/settings/store';
import { trackTabOrder } from '../lib/tabOrder';
import { trackTabFit } from '../lib/tabFit';
import DockNewTab from './DockNewTab.vue';
import DockTab from './DockTab.vue';
import DockStartCard from './DockStartCard.vue';
import ProjectTabRows from './ProjectTabRows.vue';

defineProps<{ activeKey: string | null }>();
defineSlots<Record<`panel-${string}`, (props: { params: Record<string, unknown>; api: DockviewPanelApi }) => unknown>>();
const emit = defineEmits<{ ready: [event: DockviewReadyEvent] }>();

const dock = useDock();
const phone = useIsPhone();
const slots = useSlots();
const panelSlots = computed(() => Object.keys(slots).filter((name): name is `panel-${string}` => name.startsWith('panel-')));
const { values } = useSettings();
const subscriptions: { dispose(): void }[] = [];
const readyApi = shallowRef<DockviewApi | null>(null);
const host = useTemplateRef<HTMLElement>('host');
const messages = computed(() => ({
  panelOpened: (title: string) => t('workbench.dock.announce.opened', { title }),
  panelClosed: (title: string) => t('workbench.dock.announce.closed', { title }),
  groupMaximized: (title: string) => t('workbench.dock.announce.maximized', { title }),
  groupRestored: (title: string) => t('workbench.dock.announce.restored', { title }),
  closeTab: (title: string) => t('workbench.dock.announce.close', { title }),
  closeTabPlain: () => t('workbench.dock.announce.closePlain'),
}));

function onReady(event: DockviewReadyEvent) {
  const api = event.api;
  readyApi.value = api;
  subscriptions.push(...trackTabOrder(api, dock.isLoading));
  if (host.value) subscriptions.push(...trackTabFit(host.value, api));
  emit('ready', event);
}

onBeforeUnmount(() => {
  for (const subscription of subscriptions) subscription.dispose();
  readyApi.value = null;
});
</script>

<template>
  <div ref="host" class="dock" :data-tabs="values['workbench.tabs']">
    <ProjectTabRows v-if="values['workbench.tabs'] === 'projects' && !phone" :api="readyApi" />
    <DockviewVue class="dockview" :theme="themeLight" :disable-dnd="phone" dnd-strategy="pointer" drop-sizing="split" :disable-floating-groups="true" :messages="messages" @ready="onReady">
      <template v-for="name in panelSlots" :key="name" #[name]="scope">
        <slot :name="name" v-bind="scope" />
      </template>
      <template #rightHeaderActions>
        <DockNewTab />
      </template>
      <template #defaultTab="{ api }">
        <DockTab :panel="api" :active="api.id === activeKey" @dblclick="dock.toggleMaximize(api.id)" />
      </template>
      <template #watermark>
        <DockStartCard />
      </template>
    </DockviewVue>
    <div class="announcer" aria-live="polite" data-testid="dock-announcement"><span :key="dockAnnouncement.n">{{ dockAnnouncement.text }}</span></div>
  </div>
</template>

<style scoped>
.dock {
  flex: 1;
  min-width: 0;
  min-height: 0;
}

.dock {
  position: relative;
}

.dock :deep(.dockview) {
  height: 100%;
}

.announcer {
  position: absolute;
  width: 1px;
  height: 1px;
  overflow: hidden;
  clip-path: inset(50%);
  white-space: nowrap;
}

.dock[data-tabs='projects'] {
  display: flex;
  flex-direction: column;
}

.dock[data-tabs='projects'] :deep(.dockview) {
  flex: 1;
  height: auto;
  min-height: 0;
}

.dock[data-tabs='projects'] :deep(.dv-tabs-and-actions-container) {
  display: none;
}

:root[data-vr-viewport='phone'] .dock :deep(.dv-tabs-and-actions-container) {
  display: none;
}

.dock :deep(.dv-tabs-and-actions-container) {
  border-bottom: 1px solid var(--vr-color-border);
  -webkit-user-select: none;
  user-select: none;
}

.dock :deep(.dv-right-actions-container) {
  height: calc(var(--dv-tabs-and-actions-container-height) - 1px);
}

.dock :deep(.dv-right-actions-container .dv-vue-part) {
  display: flex;
  align-items: center;
}

:root[data-vr-viewport='phone'] .dock :deep(.dockview-theme-light),
:root:not([data-vr-mobile-gradient='off']) .dock :deep(.dockview-theme-light) {
  --dv-group-view-background-color: transparent;
}

.dock :deep(.dockview-theme-light) {
  color-scheme: inherit;
  --dv-group-view-background-color: var(--vr-color-surface);
  --dv-tabs-and-actions-container-background-color: var(--vr-color-surface);
  --dv-tabs-and-actions-container-font-size: var(--vr-font-size-xs);
  --dv-activegroup-visiblepanel-tab-background-color: var(--vr-color-surface-muted);
  --dv-activegroup-hiddenpanel-tab-background-color: var(--vr-color-surface);
  --dv-inactivegroup-visiblepanel-tab-background-color: var(--vr-color-surface-muted);
  --dv-inactivegroup-hiddenpanel-tab-background-color: var(--vr-color-surface);
  --dv-activegroup-visiblepanel-tab-color: var(--vr-color-text);
  --dv-activegroup-hiddenpanel-tab-color: var(--vr-color-text-muted);
  --dv-inactivegroup-visiblepanel-tab-color: var(--vr-color-text-muted);
  --dv-inactivegroup-hiddenpanel-tab-color: var(--vr-color-text-muted);
  --dv-tab-divider-color: var(--vr-color-border);
  --dv-separator-border: var(--vr-color-border);
  --dv-paneview-header-border-color: var(--vr-color-border);
  --dv-icon-hover-background-color: var(--vr-color-nav-hover);
  --dv-drag-over-background-color: var(--vr-color-nav-active);
  --dv-scrollbar-background-color: var(--vr-color-nav-active);
  --dv-tabs-container-scrollbar-color: var(--vr-color-nav-active);
  --dv-transition-duration: var(--vr-motion-base);
}

:root.vr-reduce-motion .dock :deep(:is([class^='dv-'], [class*=' dv-'])) {
  transition: none;
}

@media (prefers-reduced-motion: reduce) {
  :root .dock :deep(:is([class^='dv-'], [class*=' dv-'])) {
    transition: none;
  }
}

.dock[data-tabs='scroll'] :deep(.dv-scrollable .dv-scrollbar-horizontal) {
  display: none;
}

.dock[data-tabs='scroll'] :deep(.dv-tabs-container) {
  scrollbar-width: none;
}

.dock[data-tabs='scroll'] :deep(.dv-tabs-container::-webkit-scrollbar) {
  display: none;
}

.dock[data-tabs='scroll'] :deep(.dv-tabs-container .dv-tab) {
  flex: none;
  width: var(--dock-tab-inner, var(--dock-tab-width, auto));
  margin: 0 var(--dock-tab-edge, 0px);
  box-sizing: border-box;
  overflow: hidden;
}

.dock[data-tabs='scroll'] :deep(.dv-tabs-container[data-fit-content] .dv-tab) {
  width: auto;
  max-width: var(--dock-tab-inner, var(--dock-tab-width));
}

.dock :deep(.dv-tab:hover .close),
.dock :deep(.dv-tab:focus-within .close) {
  visibility: visible;
}

.dock[data-tabs='wrap'] :deep(.dv-tabs-and-actions-container) {
  height: auto;
  min-height: var(--dv-tabs-and-actions-container-height);
  align-items: flex-start;
}

.dock[data-tabs='wrap'] :deep(.dv-tabs-container) {
  flex-wrap: wrap;
  height: auto;
  overflow: visible;
  align-content: flex-start;
}

.dock[data-tabs='wrap'] :deep(.dv-tabs-container .dv-tab) {
  max-width: 100%;
  height: var(--dv-tabs-and-actions-container-height);
}

.dock[data-tabs='wrap'] :deep(.dv-scrollbar),
.dock[data-tabs='wrap'] :deep(.dv-tabs-overflow-dropdown-root) {
  display: none;
}
</style>
