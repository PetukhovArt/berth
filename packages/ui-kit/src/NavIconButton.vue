<script setup lang="ts">
import Badge from './Badge.vue';
import { VButton } from './Button';

defineProps<{
  label: string;
  active?: boolean;
  count?: number;
  tone?: 'secondary' | 'success' | 'info' | 'warn' | 'danger' | 'contrast';
}>();
</script>

<template>
  <VButton
    class="nav-button"
    text
    severity="secondary"
    size="small"
    :aria-label="label"
    :aria-current="active ? 'page' : undefined"
  >
    <template #icon>
      <span class="icon-face" aria-hidden="true"><slot /></span>
      <span v-if="count" class="marker" aria-hidden="true">
        <Badge class="number" :value="count" :severity="tone" :max="9" size="xs" />
        <Badge class="dot" :severity="tone" dot />
      </span>
    </template>
  </VButton>
</template>

<style scoped>
.nav-button.p-button {
  position: relative;
  container: nav-icon / inline-size;
  display: grid;
  place-items: center;
  inline-size: 100%;
  min-inline-size: 0;
  block-size: 28px;
  min-block-size: 28px;
  padding: 0;
  border: 0;
  border-color: transparent;
  overflow: visible;
  background: transparent;
  color: var(--vr-color-text-muted);
}

.nav-button.p-button:hover:not(:disabled),
.nav-button.p-button:active:not(:disabled) {
  border: 0;
  border-color: transparent;
  background: transparent;
}

.icon-face {
  display: grid;
  place-items: center;
  inline-size: min(28px, 100cqi);
  block-size: 28px;
  border-radius: var(--vr-radius-md);
}

.nav-button:hover:not(:disabled) .icon-face { background: var(--vr-color-nav-hover); }
.nav-button[aria-current='page'] .icon-face {
  background: var(--vr-color-nav-active);
  color: var(--vr-color-nav-active-text, var(--vr-color-accent));
}

.marker {
  position: absolute;
  inset-block-start: 1px;
  inset-inline-start: calc(50% + 9px);
  pointer-events: none;
}

.marker :deep(.number) {
  display: flex;
  padding-inline: 1px;
  font-size: calc(var(--vr-font-size-3xs) * 0.9);
  font-variant-numeric: tabular-nums;
}
.marker :deep(.dot) { display: none; }

@container nav-icon (width < 49px) {
  .marker { inset-block-start: 3px; inset-inline-start: calc(50% + 9px); }
  .marker :deep(.number) { display: none; }
  .marker :deep(.dot) {
    display: block;
    inline-size: 5px;
    min-inline-size: 5px;
    block-size: 5px;
    padding: 0;
    box-shadow: 0 0 0 1px var(--vr-color-surface);
  }

  .marker :deep(.dot.p-badge-secondary) { background: var(--vr-color-text-muted); }
}
</style>
