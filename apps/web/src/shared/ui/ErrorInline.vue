<script setup lang="ts">
import { VButton, VMessage } from './kit';
import { t } from '../lib/i18n/i18n';

defineProps<{ message: string }>();
defineEmits<{ retry: [] }>();
</script>

<template>
  <VMessage class="error" severity="error">
    <span class="row">
      <span class="text">{{ message }}</span>
      <VButton :label="t('common.retry')" size="small" severity="secondary" @click="$emit('retry')" />
    </span>
  </VMessage>
</template>

<style scoped>
.error {
  margin: var(--vr-space-4);
}

.row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-2) var(--vr-space-3);
}

.text {
  flex: 1 1 10rem;
  min-width: 0;
  overflow-wrap: anywhere;
}
</style>
