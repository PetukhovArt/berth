<script setup lang="ts">
import { computed, useTemplateRef } from 'vue';
import { Archive, Ellipsis, MessageSquare, Pin, RotateCcw } from '../../../shared/ui/icons';
import { VBadge, VButton, VContextMenu, VMessage, vTooltip } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { archiveAgent, call, openChannelFor, useAction } from '../../../entities/session';
import { toggleWorkItemPin, type WorkItemGroup } from '../../../features/work-tree';
const props = defineProps<{ group: WorkItemGroup; badge?: boolean }>();

const menu = useTemplateRef<InstanceType<typeof VContextMenu>>('menu');
const action = useAction();
const pinLabel = computed(() => t(props.group.pinned ? 'factory.group.unpin' : 'factory.group.pin'));

const items = computed(() => {
  const { key, failedStage, agents } = props.group;
  const risky = [
    ...(failedStage ? [{ key: 'retry', glyph: RotateCcw, label: t('factory.group.retry', { stage: failedStage }), command: () => void action.run(async () => void (await call({ RetryWorkItem: { key } }))) }] : []),
    ...(agents.length ? [{ key: 'archive', glyph: Archive, label: t('factory.group.archive'), command: () => void action.run(async () => void (await Promise.all(agents.map(archiveAgent)))) }] : []),
  ];
  return [
    { key: 'channel', glyph: MessageSquare, label: t('factory.group.openChannel'), command: () => void openChannelFor(key) },
    { key: 'pin', glyph: Pin, label: pinLabel.value, command: () => toggleWorkItemPin(key) },
    ...(risky.length ? [{ separator: true }, ...risky] : []),
  ];
});
</script>

<template>
  <template v-if="badge">
    <VBadge v-tooltip="t('factory.group.count', { count: group.count })" :value="group.count" severity="secondary" size="small" data-testid="work-item-count" />
    <VButton v-if="group.pinned" v-tooltip="pinLabel" class="icon" text severity="secondary" size="small" :aria-label="pinLabel" aria-pressed="true" data-testid="work-item-pin" @click="toggleWorkItemPin(group.key)">
      <template #icon><Pin :size="14" /></template>
    </VButton>
  </template>
  <template v-else>
    <VButton v-if="!group.pinned" v-tooltip="pinLabel" class="icon" text severity="secondary" size="small" :aria-label="pinLabel" aria-pressed="false" data-testid="work-item-pin" @click="toggleWorkItemPin(group.key)">
      <template #icon><Pin :size="14" /></template>
    </VButton>
    <VButton v-tooltip="t('factory.group.actions')" class="icon" text severity="secondary" size="small" :aria-label="t('factory.group.actions')" aria-haspopup="menu" :loading="action.busy.value" data-testid="work-item-menu" @click="menu?.show($event)">
      <template #icon><Ellipsis :size="14" /></template>
    </VButton>
    <VContextMenu ref="menu" :model="items">
      <template #item="{ item, props: itemProps }">
        <a v-bind="itemProps.action" :data-testid="`work-item-menu-${item.key}`"><component :is="item.glyph" :size="14" />{{ item.label }}</a>
      </template>
    </VContextMenu>
    <VMessage v-if="action.error.value" class="inline" severity="error" size="small" data-testid="work-item-error">{{ action.error.value }}</VMessage>
  </template>
</template>

<style scoped>
.icon {
  flex: none;
  width: 22px;
  height: 22px;
}

.icon[aria-pressed='true'] {
  color: var(--vr-color-accent);
}
</style>
