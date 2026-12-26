<script setup lang="ts">
import { ArrowDown } from '../icons';
import { VButton, vTooltip } from '../kit';
import { t } from '../../lib/i18n/i18n';

defineProps<{ unseen: boolean }>();
const emit = defineEmits<{ jump: [] }>();
</script>

<template>
  <div class="jump">
    <VButton v-tooltip.top="t('common.jumpToLatest')" class="jump-button" severity="secondary" rounded :aria-label="t('common.jumpToLatest')" data-testid="jump-to-latest" @click="emit('jump')">
      <template #icon><ArrowDown :size="16" /></template>
    </VButton>
    <span v-if="unseen" class="dot" data-testid="jump-to-latest-unseen" />
  </div>
</template>

<style scoped>
.jump {
  position: absolute;
  right: var(--vr-space-4);
  bottom: var(--vr-space-3);
  z-index: 2;
}

.jump-button {
  --p-button-icon-only-width: var(--vr-size-row);
  width: var(--vr-size-row);
  height: var(--vr-size-row);
  background: var(--vr-color-surface-raised);
  box-shadow: var(--vr-shadow-popover);
}

.dot {
  position: absolute;
  top: 0;
  right: 0;
  width: 0.6em;
  height: 0.6em;
  font-size: var(--vr-font-size-xs);
  border-radius: var(--vr-radius-full);
  background: var(--vr-color-accent);
  box-shadow: 0 0 0 2px var(--vr-color-surface);
  pointer-events: none;
}

:root[data-vr-viewport='phone'] .jump-button {
  --p-button-icon-only-width: var(--vr-size-touch);
  width: var(--vr-size-touch);
  height: var(--vr-size-touch);
}

@media (pointer: coarse) {
  .jump-button {
    --p-button-icon-only-width: var(--vr-size-touch);
    width: var(--vr-size-touch);
    height: var(--vr-size-touch);
  }
}
</style>
