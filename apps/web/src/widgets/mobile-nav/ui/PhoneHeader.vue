<script setup lang="ts">
import { computed } from 'vue';
import { Command, Plus } from '../../../shared/ui/icons';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { hostText } from '../../../shared/lib/i18n/hostText';
import { paletteOpen } from '../../../shared/lib/commands/context';
import PhoneMenuButton from '../../../shared/ui/PhoneMenuButton.vue';
import RemoteConnectionStatus from '../../../shared/ui/RemoteConnectionStatus.vue';
import { remoteConnection } from '../../../bridge';
import { useDock } from '../../../shared/model/dock';
import { view } from '../../../shared/model/nav';
import { isExternalPanel, useBerth, useSessionDock } from '../../../entities/session';
import { startNewSession } from '../../../features/new-session';
import { ConnectorErrors } from '../../../features/work-tree';
import { VButton, vTooltip } from '../../../shared/ui/kit';

const props = withDefaults(defineProps<{ ready?: boolean }>(), { ready: true });
const { t } = useI18n();
const berth = useBerth();
const { activeKey, activeTitle } = useDock();
const { activeSession } = useSessionDock();
const session = computed(() => view.value.kind === 'agents' ? activeSession.value : undefined);
const history = computed(() => view.value.kind === 'agents' && !!activeKey.value && isExternalPanel(activeKey.value));
const offline = computed(() => {
  const connection = berth?.connection.value;
  if (!connection || connection.state === 'connected') return null;
  if (connection.state === 'incompatible') return hostText(connection.message) ?? t('agents.notices.incompatible');
  if (connection.state === 'remote_unavailable') return t('workbench.launch.remoteTitle');
  return t(`agents.notices.${connection.state}`);
});

const title = computed(() => {
  if (view.value.kind === 'jira') return t('shell.nav.jira');
  if (view.value.kind === 'confluence') return t('shell.nav.confluence');
  return activeKey.value ? activeTitle.value : 'Berth';
});
const canCreate = computed(() => props.ready && view.value.kind === 'agents' && !activeKey.value && !!berth);
</script>

<template>
  <header v-if="ready && !session && !history && view.kind !== 'settings'" class="phone-bar" data-testid="phone-header">
    <PhoneMenuButton class="icon" />
    <div class="identity">
      <h1 class="title vr-truncate" data-testid="phone-header-title">{{ title }}</h1>
      <RemoteConnectionStatus v-if="remoteConnection && remoteConnection !== 'connected'" data-testid="phone-header-connection" />
      <p v-else-if="offline" class="sub vr-truncate" data-tone="offline" role="status" data-testid="phone-header-connection">{{ offline }}</p>
    </div>
    <ConnectorErrors />
    <VButton v-tooltip="t('mobile.commands')" class="icon" text severity="secondary" :aria-pressed="paletteOpen" :aria-label="t('mobile.commands')" data-testid="phone-header-commands" @click="paletteOpen = !paletteOpen">
      <template #icon><Command :size="16" /></template>
    </VButton>
    <VButton v-if="canCreate" v-tooltip="t('agents.newSession.action')" class="icon" severity="secondary" :aria-label="t('agents.newSession.action')" data-testid="phone-header-new" @click="startNewSession()">
      <template #icon><Plus :size="20" /></template>
    </VButton>
  </header>
</template>

<style scoped>
.phone-bar {
  display: flex;
  flex: none;
  align-items: center;
  gap: var(--vr-space-2);
  min-height: 3.5rem;
  padding: var(--vr-space-2) var(--vr-page-gutter);
  background: transparent;
  padding-inline: var(--vr-space-4);
}

.identity {
  display: flex;
  flex: 1;
  flex-direction: column;
  min-width: 0;
  text-align: center;
}

.title {
  margin: 0;
  font-size: var(--vr-font-size-lg);
  font-weight: 600;
  line-height: 1.25;
}

.identity .title {
  align-self: center;
  max-width: 100%;
}

.sub {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.sub[data-tone='offline'] {
  color: var(--vr-status-limit);
}

.phone-bar .icon {
  border-radius: 50%;
  color: var(--vr-color-text);
  background: var(--vr-mobile-pill-surface);
  border: 1px solid var(--vr-mobile-pill-stroke);
  box-shadow: inset 0 1px 0 var(--vr-mobile-pill-highlight), var(--vr-mobile-shadow-pill);
  -webkit-backdrop-filter: var(--vr-mobile-pill-backdrop);
  backdrop-filter: var(--vr-mobile-pill-backdrop);
  display: inline-flex;
  flex: none;
  align-items: center;
  justify-content: center;
  width: var(--vr-size-touch);
  height: var(--vr-size-touch);
  padding: 0;
}

.icon[aria-pressed='true'] {
  color: var(--vr-color-text);
  background: var(--vr-color-nav-active);
}

</style>
