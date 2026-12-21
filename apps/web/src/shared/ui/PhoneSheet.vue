<script setup lang="ts">
import { VDialog } from './kit';

defineProps<{ label: string }>();
const visible = defineModel<boolean>({ required: true });
</script>

<template>
  <VDialog v-model:visible="visible" class="phone-sheet" position="bottom" modal dismissable-mask
    :draggable="false" :show-header="false" :aria-label="label">
    <slot />
  </VDialog>
</template>

<style scoped>
:global(.p-dialog-mask .p-dialog.p-component.phone-sheet) {
  --vr-size-control: calc(var(--vr-size-touch) + var(--vr-space-1));
  --vr-size-row-touch: var(--vr-size-control);
  --vr-size-row: var(--vr-size-control);
  height: auto !important;
  max-height: calc(var(--vr-app-height, 100dvh) - var(--vr-size-touch)) !important;
  border-radius: var(--vr-radius-2xl) var(--vr-radius-2xl) 0 0;
  padding-top: var(--vr-space-3);
}
:global(.phone-sheet .p-dialog-content) { padding: var(--vr-space-3); }
:global(.phone-sheet .p-menu) { width: 100%; border: none; background: none; }
:global(.phone-sheet .p-menu-item-link),
:global(.phone-sheet .p-dialog-content button) { min-height: var(--vr-size-control); }
</style>
