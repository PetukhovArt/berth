<script setup lang="ts">
import { computed } from 'vue';
import type { DockviewPanelApi } from 'dockview-vue';
import { HarnessIcon, StatusIcon, useExternalSessions, type Harness } from '../../../entities/session';
import { SessionViewSwitch } from '../../../features/session-view-switch';
import { t } from '../../../shared/lib/i18n/i18n';
import { useIsPhone } from '../../../shared/ui/kit';
import PhoneMenuButton from '../../../shared/ui/PhoneMenuButton.vue';

const props = defineProps<{ panel: DockviewPanelApi; active: boolean; harness: Harness; sessionId: string }>();
const external = useExternalSessions();
const session = computed(() => external?.anyByKey.value.get(props.panel.id));
const phone = useIsPhone();
</script>

<template>
  <header class="title-line" data-testid="history-header">
    <PhoneMenuButton v-if="phone" class="bar-button" />
    <HarnessIcon :harness="harness" :size="14" />
    <h2 class="title vr-truncate">{{ session?.title ?? sessionId }}</h2>
    <span v-if="session" class="status" data-testid="conversation-status" :data-running="session.running" :data-status="session.status">
      <StatusIcon :status="session.status" :unseen="false" />
      {{ t(`agents.status.${session.status}`) }}
    </span>
    <span class="activity-slot" :data-activity-panel="encodeURIComponent(panel.id)" />
    <SessionViewSwitch :panel="panel" :active="active" minimal history />
  </header>
</template>

<style scoped>
.activity-slot { display: contents; }
.title-line {
  position: relative;
  flex: none;
  padding: var(--vr-space-2) var(--vr-space-4);
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  min-width: 0;
}

.bar-button {
  flex: none;
  width: var(--vr-size-touch);
  height: var(--vr-size-touch);
  padding: 0;
  border-radius: 50%;
  color: var(--vr-color-text);
  background: var(--vr-phone-control);
  box-shadow: var(--vr-phone-shadow);
}

.title {
  flex: 1;
  margin: 0;
  font-size: var(--vr-font-size-base);
  font-weight: 600;
}

.status {
  display: inline-flex;
  flex: none;
  align-items: center;
  gap: var(--vr-space-1);
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}
:root[data-vr-viewport='phone'] .title-line {
  min-height: var(--vr-size-touch);
  padding: 6px var(--vr-space-4);
}
:root[data-vr-viewport='phone'] .title-line :deep(button) {
  min-width: var(--vr-size-touch);
  min-height: var(--vr-size-touch);
}
</style>
