<script setup lang="ts">
import { computed, defineAsyncComponent, ref, watch } from 'vue';
import { isFirstRun, useLaunch } from '../../widgets/first-run';
import { useBerth } from '../../entities/session';
import { AgentsView } from '../../pages/agents';
import { CleanupDialog } from '../../features/cleanup';
import { CommandPalette } from '../../widgets/command-palette';
import { paletteOpen } from '../../shared/lib/commands/context';
import { UnsavedDialog } from '../../features/unsaved-changes';
import { HotHost } from '../../widgets/hot';
import { AttentionToasts } from '../../features/attention';
import { MobileNav, PhoneHeader } from '../../widgets/mobile-nav';
import { useIsPhone } from '../../shared/ui/kit';
import { Sidebar } from '../../widgets/project-tree';
import { TitleBar, WorkspaceConsole } from '../../widgets/title-bar';
import { ChangesDialog, ReleaseDialog, UpdateDialog } from '../../features/update';
import { view, viewBeforeSettings, type View } from '../../shared/model/nav';
import { settingsPreview } from '../../shared/model/settingsPreview';
import { firstRunActive } from '../../shared/model/firstRun';
import { WorkspaceSwitcher } from '../../features/manage-workspace';
import { openReview, reviveReview } from '../../entities/merge-request';
import { useDock } from '../../shared/model/dock';
import { SearchPopup, reviveSearch } from '../../widgets/search';
import { reviveRules } from '../../entities/rule';
import { reviveWork } from '../../entities/work';
import { reviveFactory } from '../../entities/factory';
import { reviveApp } from '../../entities/app';
import { reviveIssue } from '../../entities/jira-issue';
import { VoiceIndicator } from '../../features/voice-input';
import { isDesktop } from '../../bridge';

const SettingsView = defineAsyncComponent(() => import('../../pages/settings').then((m) => m.SettingsView));
const ConfluenceView = defineAsyncComponent(() => import('../../pages/confluence').then((m) => m.ConfluenceView));
const JiraView = defineAsyncComponent(() => import('../../pages/jira').then((m) => m.JiraView));

const mobile = useIsPhone();
const visibleView = computed<View>(() => view.value.kind === 'settings' && !mobile.value && settingsPreview.value === 'dialog' ? viewBeforeSettings.value ?? { kind: 'agents' } : view.value);
const berth = useBerth();
const consoleVisible = ref(false);
let consoleTrigger: HTMLElement | undefined;
function showWorkspaceConsole(trigger?: HTMLElement) {
  consoleTrigger = trigger;
  consoleVisible.value = true;
}
function restoreConsoleFocus() {
  const trigger = consoleTrigger;
  if (trigger?.isConnected) trigger.focus({ preventScroll: true });
}
const launch = useLaunch(berth);
const launching = computed(() => view.value.kind === 'agents' && launch.value.kind !== 'ready');
const firstRun = computed(() => view.value.kind === 'agents' && (launch.value.kind === 'starting' || isFirstRun(berth?.entities.value)));
watch(firstRun, (value) => (firstRunActive.value = value), { immediate: true });
const viewKey = 'berth.view.v2';

useDock().revivable(reviveReview);
useDock().revivable(reviveSearch);
useDock().revivable(reviveRules);
useDock().revivable(reviveWork);
useDock().revivable(reviveFactory);
useDock().revivable(reviveIssue);
useDock().revivable(reviveApp);

try {
  view.value = JSON.parse(localStorage.getItem(viewKey) ?? '') as View;
} catch {
  view.value = { kind: 'agents' };
}
watch(
  view,
  (value) => {
    if (value.kind === 'reviews') {
      view.value = { kind: 'agents' };
      if (value.open) openReview(value.open);
      return;
    }
    localStorage.setItem(viewKey, JSON.stringify(value));
  },
  { immediate: true },
);
</script>

<template>
  <div class="shell">
    <TitleBar v-if="isDesktop" @console="showWorkspaceConsole" />
    <div class="body" :data-mobile="mobile" :data-first-run="firstRun || launching">
      <Sidebar v-if="!mobile && !firstRun && !launching">
        <template v-if="!isDesktop && berth" #console>
          <WorkspaceSwitcher console compact @console="showWorkspaceConsole" />
        </template>
      </Sidebar>
      <main class="pane vt-main">
        <PhoneHeader v-if="mobile" />
        <KeepAlive include="AgentsView">
          <AgentsView v-if="visibleView.kind === 'agents'" />
          <JiraView v-else-if="visibleView.kind === 'jira'" />
          <ConfluenceView v-else-if="visibleView.kind === 'confluence'" />
        </KeepAlive>
        <SettingsView v-if="view.kind === 'settings'" />
      </main>
      <MobileNav v-if="mobile" class="mobile-nav" />
      <AttentionToasts v-if="isDesktop" />
    </div>
    <WorkspaceConsole v-if="berth" v-model:visible="consoleVisible" @dismiss="restoreConsoleFocus" />
    <SearchPopup />
    <UnsavedDialog />
    <UpdateDialog v-if="isDesktop" />
    <ReleaseDialog v-if="isDesktop" />
    <ChangesDialog v-if="isDesktop" />
    <CleanupDialog v-if="isDesktop" />
    <HotHost />
    <VoiceIndicator />
    <Transition name="palette">
      <CommandPalette v-if="paletteOpen" />
    </Transition>
  </div>
</template>

<style scoped>
.shell {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-width: 0;
  overflow: hidden;
}

.body {
  position: relative;
  display: grid;
  flex: 1;
  grid-template-columns: auto minmax(0, 1fr);
  min-height: 0;
  min-width: 0;
}

.body[data-first-run='true'] {
  grid-template-columns: minmax(0, 1fr);
}

.body[data-mobile='true'] {
  grid-template-rows: minmax(0, 1fr) auto;
  grid-template-columns: minmax(0, 1fr);
}

@media (orientation: landscape) {
  .body[data-mobile='true'] {
    grid-template-rows: minmax(0, 1fr);
    grid-template-columns: auto minmax(0, 1fr);
  }

  .body[data-mobile='true'] > .mobile-nav {
    order: -1;
  }

  .body[data-mobile='true'] > .pane {
    padding-bottom: var(--vr-safe-bottom);
  }
}

.body {
  --sidebar-text: var(--vr-theme-sidebar-text, var(--vr-color-text));
  --sidebar-selected: var(--vr-theme-selected, var(--vr-color-nav-active));
  --sidebar-panel: var(--vr-theme-panel, var(--vr-color-surface-muted));
  --sidebar-success: var(--vr-theme-success, var(--vr-status-live));
  --sidebar-warning: var(--vr-theme-warning, var(--vr-status-feedback));
  --sidebar-error: var(--vr-theme-error, var(--vr-status-crashed));
}

.body > .sidebar {
  --vr-color-text: var(--sidebar-text);
  --vr-color-nav-active: var(--sidebar-selected);
  --vr-color-surface-muted: var(--sidebar-panel);
  --vr-status-live: var(--sidebar-success);
  --vr-status-feedback: var(--sidebar-warning);
  --vr-status-crashed: var(--sidebar-error);
  background: var(--vr-theme-sidebar, var(--vr-color-surface));
  border-right: 1px solid var(--vr-theme-border, var(--vr-color-border));
}

.pane {
  display: flex;
  flex-direction: column;
  min-height: 0;
  min-width: 0;
  overflow: hidden;
  background: var(--vr-color-canvas);
}
</style>
