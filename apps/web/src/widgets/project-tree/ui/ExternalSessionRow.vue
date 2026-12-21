<script setup lang="ts">
import { computed, useTemplateRef } from 'vue';
import { VContextMenu, VMessage, VMiddleTruncate, VRowButton, vTooltip } from '../../../shared/ui/kit';
import { copyText } from '../../../shared/lib/atlassian';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { primaryPressed } from '../../../shared/lib/platform';
import HarnessIcon from '../../../shared/ui/HarnessIcon.vue';
import { archiveExternal, externalOrigin, resumeCommand, type ExternalSession, StatusDot, useAction } from '../../../entities/session';
import { sessionMarkActions } from '../../../features/work-tree';
import SessionLocation from './SessionLocation.vue';
const props = defineProps<{ session: ExternalSession; active: boolean; workspace?: boolean; when?: string; where?: string }>();
const emit = defineEmits<{ 'return-focus': []; open: [split: boolean] }>();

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
        <span class="session-marks"><StatusDot v-if="!workspace" :status="session.status" :unseen="false" /><HarnessIcon :harness="session.harness" :size="workspace ? 16 : 12" /></span>
      </template>
      <SessionLocation v-if="where" class="name" :name="session.title" :where="where" :workspace="workspace" :running="workspace && session.running && session.status === 'running'" />
      <VMiddleTruncate v-else class="name" :text="session.title" />
      <template v-if="!workspace" #trailing><span class="label">{{ session.running ? t(`agents.status.${session.status}`) : (when ?? formatRelative(session.updated_at)) }}</span></template>
    </VRowButton>
    <VContextMenu ref="menu" :model="menuItems" @keydown.esc="workspace && emit('return-focus')">
      <template #item="{ item, props: itemProps }">
        <a v-bind="itemProps.action" :data-testid="`external-menu-${item.key}`">{{ item.label }}</a>
      </template>
    </VContextMenu>
    <VMessage v-if="action.error.value" class="row-error" severity="error" size="small" data-testid="external-error">{{ action.error.value }}</VMessage>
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

.row[data-running='true'][data-status='waiting'] .label {
  color: var(--vr-status-feedback);
}

.row-error {
  margin: 0 var(--vr-space-2) var(--vr-space-1) var(--vr-space-5);
}
</style>
