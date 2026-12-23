<script setup lang="ts">
import type { Component } from 'vue';

defineProps<{ title?: string; description?: string; icon?: Component; compact?: boolean }>();
</script>

<template>
  <div class="vr-empty-state" :class="{ compact }">
    <div v-if="$slots.icon || icon" class="icon" aria-hidden="true">
      <slot name="icon">
        <component :is="icon" v-if="icon" :size="compact ? 18 : 22" :stroke-width="1.6" />
      </slot>
    </div>
    <h3 v-if="$slots.title || title" class="title">
      <slot name="title">{{ title }}</slot>
    </h3>
    <p v-if="$slots.description || description" class="description">
      <slot name="description">{{ description }}</slot>
    </p>
    <div v-if="$slots.action" class="actions">
      <slot name="action" />
    </div>
  </div>
</template>

<style scoped>
.vr-empty-state {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--vr-space-2);
  padding: var(--vr-space-6) var(--vr-space-4);
  text-align: center;
  border: 1px dashed var(--vr-color-border-strong);
  border-radius: var(--vr-radius-lg);
}

.vr-empty-state.compact {
  align-items: flex-start;
  margin: var(--vr-space-2) 0;
  padding: var(--vr-space-4);
  text-align: left;
}

.icon {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 36px;
  height: 36px;
  color: var(--vr-color-text-muted);
  background: var(--vr-color-surface-muted);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-md);
}

.compact .icon {
  width: 30px;
  height: 30px;
}

.title {
  margin: 0;
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
  color: var(--vr-color-text);
}

.compact .title {
  font-size: var(--vr-font-size-label);
}

.description {
  margin: 0;
  max-width: 34rem;
  font-size: var(--vr-font-size-xs);
  line-height: 1.5;
  color: var(--vr-color-text-muted);
}

.actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: center;
  gap: var(--vr-space-2);
  margin-top: var(--vr-space-1);
}

.compact .actions {
  justify-content: flex-start;
  gap: 6px;
}
</style>
