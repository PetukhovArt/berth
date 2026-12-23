<script setup lang="ts">
import { computed, defineAsyncComponent, onMounted, onUnmounted, ref, watch, watchPostEffect } from 'vue';
import { isFirstRun, useLaunch } from '../../widgets/first-run';
import { t } from '../../shared/lib/i18n/i18n';
import { useBerth, useChannelUnread } from '../../entities/session';
import { AgentsView } from '../../pages/agents';
import { CleanupDialog } from '../../features/cleanup';
import { AccessDialog } from '../../features/remote-access';
import { CommandPalette } from '../../widgets/command-palette';
import { paletteOpen } from '../../shared/lib/commands/context';
import { UnsavedDialog } from '../../features/unsaved-changes';
import { HotHost } from '../../widgets/hot';
import { AttentionToasts, useInboxSummary } from '../../features/attention';
import { MobileNav, PhoneHeader } from '../../widgets/mobile-nav';
import { useIsPhone } from '../../shared/ui/kit';
import { DrawerSessions, Sidebar } from '../../widgets/project-tree';
import { TitleBar, WorkspaceConsole } from '../../widgets/title-bar';
import { ChangesDialog, ReleaseDialog, UpdateDialog } from '../../features/update';
import { openSettings, resolveSettingsHash, view, viewBeforeSettings, type View } from '../../shared/model/nav';
import { settingsPreview } from '../../shared/model/settingsPreview';
import { firstRunActive, firstRunOpen, openFirstRun } from '../../shared/model/firstRun';
import { WorkspaceSwitcher } from '../../features/manage-workspace';
import { openReview, reviveReview } from '../../entities/merge-request';
import { useDock } from '../../shared/model/dock';
import { providePhoneAttentionCount } from '../../shared/model/phone-navigation-scope';
import { SearchPopup, reviveSearch } from '../../widgets/search';
import { GettingStartedDialog } from '../../widgets/getting-started';
import { reviveRules } from '../../entities/rule';
import { reviveWork } from '../../entities/work';
import { reviveFactory } from '../../entities/factory';
import { reviveApp } from '../../entities/app';
import { reviveIssue } from '../../entities/jira-issue';
import { VoiceIndicator } from '../../features/voice-input';
import RemoteConnectionStatus from '../../shared/ui/RemoteConnectionStatus.vue';
import { isDesktop } from '../../bridge';

const SettingsView = defineAsyncComponent(() => import('../../pages/settings').then((m) => m.SettingsView));
const ConfluenceView = defineAsyncComponent(() => import('../../pages/confluence').then((m) => m.ConfluenceView));
const JiraView = defineAsyncComponent(() => import('../../pages/jira').then((m) => m.JiraView));

const mobile = useIsPhone();
const { drawerOpen } = useDock();
const inbox = useInboxSummary();
const { unread } = useChannelUnread();
providePhoneAttentionCount(computed(() => inbox.value.total + unread.value.length));
let edgeTouch: Touch | undefined;
function beginSwipe(event: TouchEvent) {
  const touch = event.touches[0];
  edgeTouch = mobile.value && !launching.value && !firstRun.value && event.touches.length === 1 && touch && touch.clientX < 32 ? touch : undefined;
}

function endSwipe(event: TouchEvent) {
  const start = edgeTouch;
  edgeTouch = undefined;
  const end = event.changedTouches[0];
  if (!start || !end || start.identifier !== end.identifier) return;
  const dx = end.clientX - start.clientX;
  if (dx > 60 && dx > 2 * Math.abs(end.clientY - start.clientY)) drawerOpen.value = true;
}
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
watchPostEffect(() => {
  if (launch.value.kind === 'ready' && !performance.getEntriesByName('startup:ready', 'mark').length) {
    performance.mark('startup:ready');
  }
});
const launching = computed(() => view.value.kind === 'agents' && launch.value.kind !== 'ready');
const firstRun = computed(() => view.value.kind === 'agents' && (launch.value.kind === 'starting' || isFirstRun(berth?.entities.value)));
watch(
  [firstRun, () => launch.value.kind === 'ready'],
  ([value, ready]) => {
    firstRunActive.value = value;
    if (value && ready && !firstRunOpen.value) openFirstRun();
  },
  { immediate: true },
);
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
function applySettingsHash() {
  const target = resolveSettingsHash(window.location.hash, isDesktop && !mobile.value);
  if (!target) return;
  openSettings(target.category, target.section ?? undefined);
}
applySettingsHash();
onMounted(() => window.addEventListener('hashchange', applySettingsHash));
onUnmounted(() => window.removeEventListener('hashchange', applySettingsHash));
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
    <a class="skip-link" href="#main-content">{{ t('shell.skipToMain') }}</a>
    <TitleBar v-if="isDesktop" @console="showWorkspaceConsole" />
    <div class="body" :data-mobile="mobile" :data-first-run="firstRun || launching">
      <Sidebar v-if="!mobile && !firstRun && !launching">
        <template v-if="!isDesktop && berth" #console>
          <WorkspaceSwitcher console compact @console="showWorkspaceConsole" />
        </template>
      </Sidebar>
      <main id="main-content" tabindex="-1" class="pane vt-main" :inert="mobile && drawerOpen" @touchstart.passive="beginSwipe" @touchend.passive="endSwipe">
        <PhoneHeader v-if="mobile" :ready="!launching && !firstRun" />
        <RemoteConnectionStatus v-if="!mobile && !launching && !firstRun" />
        <KeepAlive include="AgentsView">
          <AgentsView v-if="visibleView.kind === 'agents'" />
          <JiraView v-else-if="visibleView.kind === 'jira'" />
          <ConfluenceView v-else-if="visibleView.kind === 'confluence'" />
        </KeepAlive>
        <SettingsView v-if="view.kind === 'settings'" />
      </main>
      <MobileNav v-if="mobile && !launching && !firstRun" ready>
        <DrawerSessions />
      </MobileNav>
      <AttentionToasts v-if="isDesktop" />
    </div>
    <WorkspaceConsole v-if="berth" v-model:visible="consoleVisible" @dismiss="restoreConsoleFocus" />
    <GettingStartedDialog />
    <SearchPopup />
    <UnsavedDialog />
    <UpdateDialog v-if="isDesktop" />
    <ReleaseDialog v-if="isDesktop" />
    <ChangesDialog v-if="isDesktop" />
    <CleanupDialog v-if="isDesktop" />
    <AccessDialog v-if="isDesktop" />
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

.skip-link {
  position: fixed;
  top: var(--vr-space-2);
  left: var(--vr-space-2);
  z-index: var(--vr-z-modal);
  display: inline-flex;
  align-items: center;
  min-height: var(--vr-size-control);
  padding: var(--vr-space-2) var(--vr-space-3);
  border-radius: var(--vr-radius-md);
  background: var(--vr-color-surface-raised);
  color: var(--vr-color-text);
  font-size: var(--vr-font-size-sm);
  text-decoration: none;
  box-shadow: var(--vr-shadow-popover);
  transform: translateY(-200%);
}

.skip-link:focus-visible {
  transform: translateY(0);
  outline: 2px solid var(--vr-color-focus);
  outline-offset: 2px;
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
  --vr-phone-control: color-mix(in srgb, var(--vr-color-text) 8%, var(--vr-color-canvas));
  --vr-phone-shadow: inset 0 0 0 1px var(--vr-color-border), inset 0 1px 2px var(--vr-color-border), var(--vr-shadow-card);
  font-family: var(--vr-font-family);
  grid-template-rows: minmax(0, 1fr);
  grid-template-columns: minmax(0, 1fr);
}

.body[data-mobile='true'] > .pane {
  padding-bottom: clamp(0px, calc(var(--vr-app-height, 100dvh) + var(--vr-safe-bottom) - 100dvh), var(--vr-safe-bottom));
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
