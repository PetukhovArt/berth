<script setup lang="ts">
import { ChevronRight } from './icons';
import { VButton } from './kit';

defineProps<{ label: string; expanded: boolean }>();
</script>

<template>
  <VButton type="button" class="vr-section-toggle" size="small" text severity="secondary" :aria-expanded="expanded">
    <ChevronRight class="section-chevron vr-chevron" aria-hidden="true" />
    <span class="vr-section-label">{{ label }}</span>
    <slot />
  </VButton>
</template>

<style scoped>
.section-chevron {
  transition: transform var(--vr-motion-fast) var(--vr-motion-ease-standard);
}

[aria-expanded='true'] .section-chevron {
  transform: rotate(90deg);
}

[aria-disabled='true'] {
  cursor: default;
}
</style>
