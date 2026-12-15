<script setup lang="ts">
import { computed } from 'vue';
import { X } from '../../../shared/ui/icons';
import { VButton, VRowButton, vTooltip } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { attentionToasts, dismissAttention, openAttention } from '../model/attention';

const toasts = computed(() => [...attentionToasts.value].reverse());
</script>

<template>
  <ul v-if="toasts.length" class="toasts" data-testid="attention-toasts">
    <li v-for="toast in toasts" :key="toast.id" class="toast" :data-kind="toast.kind">
      <VRowButton class="open" data-testid="attention-toast" :title="toast.text" @click="openAttention(toast)">
        <span class="message">{{ toast.text }}</span>
      </VRowButton>
      <VButton v-tooltip="t('attention.dismiss')" class="close" text severity="secondary" size="small" :aria-label="t('attention.dismiss')" @click="dismissAttention(toast.id)">
        <template #icon><X :size="14" /></template>
      </VButton>
    </li>
  </ul>
</template>

<style scoped>
.toasts {
  position: absolute;
  inset-block-start: var(--vr-space-4);
  inset-inline-end: var(--vr-space-4);
  z-index: 20;
  max-width: min(36rem, calc(100% - 2 * var(--vr-space-4)));
  max-height: 28vh;
  overflow: auto;
  overscroll-behavior: contain;
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
  margin: 0;
  padding: 0;
  list-style: none;
}

.toast {
  display: flex;
  flex: none;
  min-width: 0;
  align-items: center;
  gap: var(--vr-space-1);
  padding: var(--vr-space-1);
  font-size: var(--vr-font-size-sm);
  color: var(--vr-color-text);
  background: var(--vr-color-surface-raised);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-lg);
  box-shadow: var(--vr-shadow-popover);
}

.open {
  min-width: 0;
  font-size: inherit;
}

.message {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.close {
  flex: none;
}
</style>
