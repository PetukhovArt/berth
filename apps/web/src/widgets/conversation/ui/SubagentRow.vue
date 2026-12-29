<script setup lang="ts">
import { computed } from 'vue';
import { CheckCircle2, LoaderCircle, Square, TriangleAlert } from '../../../shared/ui/icons';
import { VRowButton, vTooltip } from '../../../shared/ui/kit';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { modelLabel, subagentSeconds, type Subagent } from '../../../entities/session';
import { durationLabel } from '../model/duration';

const props = defineProps<{ agent: Subagent; now: number; openable: boolean }>();
const emit = defineEmits<{ open: [callId: string] }>();

const { t } = useI18n();
const seconds = computed(() => subagentSeconds(props.agent, props.now));
const ICONS = { running: LoaderCircle, done: CheckCircle2, failed: TriangleAlert, stopped: Square } as const;

function openWithArrow(event: KeyboardEvent) {
  if (!props.openable || event.defaultPrevented || event.isComposing || event.target !== event.currentTarget || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  event.preventDefault();
  event.stopPropagation();
  emit('open', props.agent.callId);
}
</script>

<template>
  <VRowButton v-tooltip="openable ? t('chat.subagents.open', { name: agent.description }) : agent.description" class="row" :disabled="!openable" :data-state="agent.state" :data-call-id="agent.callId" data-testid="subagent-row" :aria-keyshortcuts="openable ? 'ArrowRight' : undefined" @keydown.right="openWithArrow" @click="emit('open', agent.callId)">
    <template #leading><component :is="ICONS[agent.state]" :size="14" class="mark" /></template>
    <span class="text">
      <span class="name vr-truncate" data-testid="subagent-row-name">{{ agent.description }}</span>
      <span v-if="!agent.group && agent.kind !== agent.description" class="meta">
        <span class="kind">{{ agent.kind ?? t('chat.subagents.noType') }}</span>
        <span v-if="agent.model" class="model">{{ modelLabel(agent.model) }}</span>
      </span>
    </span>
    <template #trailing>
      <span class="when">
        <span v-if="seconds !== null" class="time" data-testid="subagent-row-time">{{ durationLabel(seconds) }}</span>
        <span class="state" data-testid="subagent-row-state">{{ t(`chat.subagents.state.${agent.state}`) }}</span>
      </span>
    </template>
  </VRowButton>
</template>

<style scoped>
.row {
  gap: var(--vr-space-2);
  min-height: var(--vr-size-row);
  padding-inline: var(--vr-space-3);
  color: var(--vr-color-text);
  border-radius: 0;
}

:root[data-vr-viewport='phone'] .row {
  min-height: var(--vr-size-touch);
}

.row:disabled {
  opacity: 1;
}

.mark {
  color: var(--vr-color-text-subtle);
}

.row[data-state='running'] .mark {
  color: var(--vr-status-running);
}

.row[data-state='done'] .mark {
  color: var(--vr-status-live);
}

.row[data-state='failed'] .mark {
  color: var(--vr-status-crashed);
}

.text {
  display: flex;
  flex-direction: column;
  min-width: 0;
}

.name {
  font-size: var(--vr-font-size-label);
}

.meta {
  display: flex;
  gap: var(--vr-space-2);
  min-width: 0;
  font-size: var(--vr-font-size-2xs);
  color: var(--vr-color-text-muted);
  white-space: nowrap;
}

.kind,
.model {
  overflow: hidden;
  text-overflow: ellipsis;
}

.when {
  display: flex;
  flex-direction: column;
  align-items: flex-end;
  font-size: var(--vr-font-size-2xs);
  color: var(--vr-color-text-muted);
}

.time {
  font-variant-numeric: tabular-nums;
}
</style>
