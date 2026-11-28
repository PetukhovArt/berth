<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import type { DockviewPanelApi } from 'dockview-vue';
import { X } from '../../../shared/ui/icons';
import { VButton, vTooltip } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { useBerth } from '../../../entities/session';

const props = defineProps<{ panel: DockviewPanelApi }>();

const berth = useBerth();
const failure = computed(() => {
  const session = berth?.sessions.value.get(props.panel.id)?.ref;
  return session && 'Agent' in session ? (berth?.entities.value.agents.get(session.Agent)?.resume_failure ?? null) : null;
});
const dismissed = ref(false);
watch(failure, () => {
  dismissed.value = false;
});
</script>

<template>
  <div v-if="failure && !dismissed" class="resume-notice" role="status" :data-failure="failure" data-testid="session-resume-notice">
    <span class="text">{{ t(`agents.resumeFailure.${failure}`) }}</span>
    <VButton v-tooltip="t('common.close')" size="small" text severity="secondary" :aria-label="t('common.close')" data-testid="session-resume-notice-close" @click="dismissed = true">
      <template #icon><X :size="14" /></template>
    </VButton>
  </div>
</template>

<style scoped>
.resume-notice {
  display: flex;
  flex: none;
  align-items: center;
  gap: var(--vr-space-2);
  padding: var(--vr-space-1) 14px var(--vr-space-1) 18px;
  font-size: var(--vr-font-size-sm);
  color: var(--vr-color-text);
  background: var(--vr-color-surface-muted);
  border-bottom: 1px solid var(--vr-color-border);
  border-left: 3px solid var(--vr-color-conflict);
}

.text {
  flex: 1;
  min-width: 0;
  overflow-wrap: anywhere;
}
</style>
