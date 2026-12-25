<script setup lang="ts">
import { computed, useTemplateRef } from 'vue';
import { VContextMenu, VMessage, VMiddleTruncate, VRowButton, useIsPhone, vTooltip } from '../../../shared/ui/kit';
import { copyText } from '../../../shared/lib/atlassian';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { primaryPressed } from '../../../shared/lib/platform';
import HarnessIcon from '../../../shared/ui/HarnessIcon.vue';
import { archiveExternal, externalOrigin, resumeCommand, type ExternalSession, StatusDot, useAction } from '../../../entities/session';
import { sessionMarkActions } from '../../../features/work-tree';
import SessionLocation from './SessionLocation.vue';
const props = defineProps<{ session: ExternalSession; active: boolean; workspace?: boolean; when?: string; where?: string; ambiguous?: boolean }>();
const emit = defineEmits<{ 'return-focus': []; open: [split: boolean] }>();
const phone = useIsPhone();

const { t, formatRelative, formatDate } = useI18n();
const menu = useTemplateRef<InstanceType<typeof VContextMenu>>('menu');
const action = useAction();

const origin = computed(() => externalOrigin(props.session));
const tooltip = computed(() =>
  [props.session.title, props.where, `${t(`agents.status.${props.session.status}`)} · ${formatDate(props.session.updated_at)}`, props.session.branch ? `${props.session.cwd} · ${props.session.branch}` : props.session.cwd, origin.value].filter(Boolean).join('\n'),
);
const menuItems = computed(() => [
  { key: 'open', label: t('workbench.external.open'), command: () => emit('open', false) },
  ...sessionMarkActions(props.session),
  { key: 'copy', label: t('workbench.external.copyResume'), command: () => void copyText(resumeCommand(props.session)) },
  { key: 'archive', label: t('agents.session.archive'), command: () => void action.run(() => archiveExternal(props.session)) },
]);
</script>

<template>
  <div class="external">
    <VRowButton
        :tabindex="workspace ? -1 : undefined"
      v-tooltip="{ value: tooltip, showDelay: 1000 }"
      class="row status-host"
      :active="workspace && active"
      data-testid="external-session-row"
      :data-session-id="session.id"
      :data-harness="session.harness"
      :data-status="session.status"
      :data-running="session.running"
      :data-current="active || undefined"
      @click="emit('open', primaryPressed($event))"
      @contextmenu.prevent="menu?.show($event)"
    >
      <template #leading>
        <span class="session-marks"><StatusDot v-if="!phone && !workspace" :status="session.status" :unseen="false" :alive="session.running" /><HarnessIcon :harness="session.harness" :size="phone || workspace ? 16 : 12" /></span>
      </template>
      <SessionLocation v-if="where && (!phone || ambiguous)" class="name" :name="session.title" :where="where" :workspace="workspace" />
      <span v-else-if="phone" class="name vr-truncate">{{ session.title }}</span>
      <VMiddleTruncate v-else class="name" :text="session.title" />
      <template v-if="phone || !workspace" #trailing><span class="label">{{ !phone && session.running ? t(`agents.status.${session.status}`) : (when ?? formatRelative(session.updated_at)) }}</span><StatusDot v-if="phone" :status="session.status" :unseen="false" :alive="session.running" /></template>
      <template v-else #trailing>
        <span class="workspace-status" :data-tone="session.running && session.status === 'running' ? 'running' : 'neutral'" data-testid="external-row-status">
          <span v-if="session.running && session.status === 'running'" class="workspace-status-label">{{ t('agents.status.running') }}</span>
          <StatusDot :status="session.status" :unseen="false" :alive="session.running" />
          <span v-if="!(session.running && session.status === 'running')" class="sr-only">{{ t(`agents.status.${session.status}`) }}</span>
        </span>
      </template>
    </VRowButton>
    <VContextMenu ref="menu" :model="menuItems" @keydown.esc="workspace && emit('return-focus')">
      <template #item="{ item, props: itemProps }">
        <a v-bind="itemProps.action" :data-testid="`external-menu-${item.key}`">{{ item.label }}</a>
      </template>
    </VContextMenu>
    <VMessage v-if="action.error.value" class="row-error" severity="error" data-testid="external-error">{{ action.error.value }}</VMessage>
  </div>
</template>

<style scoped>
.session-marks {
  display: inline-flex;
  align-items: center;
  gap: var(--vr-space-1);
}

.row[data-running='false'] .name {
  color: var(--vr-color-text-muted);
}

.row[data-current],
.row[data-current] .name {
  color: var(--vr-color-text);
}

.label {
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.workspace-status {
  display: inline-flex;
  flex: none;
  align-items: center;
  gap: var(--vr-space-1);
  font-size: var(--vr-font-size-xs);
  line-height: 1;
  white-space: nowrap;
}

.workspace-status[data-tone='running'] {
  color: var(--vr-status-running);
}

@container workspace-sessions (max-width: 220px) {
  .workspace-status-label {
    display: none;
  }
}

.sr-only {
  position: absolute;
  width: 1px;
  height: 1px;
  padding: 0;
  margin: -1px;
  overflow: hidden;
  clip-path: inset(50%);
  white-space: nowrap;
  border: 0;
}

.row-error {
  margin: 0 var(--vr-space-2) var(--vr-space-1) var(--vr-space-5);
}

:root[data-vr-viewport='phone'] .row {
  gap: var(--vr-space-2);
  min-height: 44px;
  padding-block: 0;
  padding-inline: var(--vr-space-2) 13px;
}

:root[data-vr-viewport='phone'] .row:has(.session-location) {
  padding-block: var(--vr-space-1);
}

:root[data-vr-viewport='phone'] .row :deep(.trailing) {
  gap: 17px;
}

:root[data-vr-viewport='phone'] .row .label {
  white-space: nowrap;
  font-variant-numeric: tabular-nums;
}

:root[data-vr-viewport='phone'] .row :deep(.status-icon) {
  inline-size: 18px;
  block-size: 18px;
}
</style>
