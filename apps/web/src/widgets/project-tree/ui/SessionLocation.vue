<script setup lang="ts">
import { VMiddleTruncate } from '../../../shared/ui/kit';

defineProps<{ name: string; where: string }>();
</script>

<template>
  <span class="session-location">
    <VMiddleTruncate :text="name" />
    <span class="where">{{ where }}</span>
  </span>
</template>

<style scoped>
.session-location {
  display: grid;
  min-width: 0;
}
.where {
  overflow: hidden;
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
  line-height: 1.3;
  text-overflow: ellipsis;
}
</style>
