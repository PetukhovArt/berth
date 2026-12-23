<script setup lang="ts">
import { VMiddleTruncate } from '../../../shared/ui/kit';

defineProps<{ name: string; where: string; workspace?: boolean }>();
</script>

<template>
  <span class="session-location" :data-workspace="workspace || undefined">
    <span v-if="workspace" class="title">{{ name }}</span>
    <VMiddleTruncate v-else :text="name" />
    <span class="meta"><span class="where">{{ where }}</span></span>
  </span>
</template>

<style scoped>
.session-location { display: grid; min-width: 0; gap: 2px; }
.title {
  overflow: hidden;
  color: inherit;
  font-weight: 500;
  line-height: 1.3;
  text-overflow: ellipsis;
  display: -webkit-box;
  -webkit-box-orient: vertical;
  -webkit-line-clamp: 2;
  overflow-wrap: anywhere;
  white-space: normal;
}
.meta { display: flex; align-items: baseline; column-gap: var(--vr-space-2); row-gap: 1px; min-width: 0; font-size: var(--vr-font-size-xs); line-height: 1.3; }
.where { flex: 1; min-width: 0; max-width: 100%; overflow: hidden; color: var(--vr-color-text-muted); text-overflow: ellipsis; white-space: nowrap; }
@container workspace-sessions (max-width: 195px) {
  .session-location[data-workspace] .where {
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 3;
    white-space: normal;
    overflow-wrap: anywhere;
  }
}

:root:not([data-vr-viewport='phone']) .where { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
</style>
