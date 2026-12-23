<script setup lang="ts">
import { onBeforeUnmount, onMounted, useTemplateRef } from 'vue';
import BackBar from './BackBar.vue';
import { pushFocusTrap, trapFocus } from './focusTrap';
import { Search } from './icons';

defineOptions({ inheritAttrs: false });
defineProps<{ label: string; testid: string; backBar?: boolean }>();
const emit = defineEmits<{ close: [] }>();
const panel = useTemplateRef<HTMLElement>('panel');
const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
let releaseTrap = () => {};

function onKeydown(event: KeyboardEvent) {
  trapFocus(panel.value, event);
}

onMounted(() => {
  releaseTrap = pushFocusTrap(panel.value);
});

onBeforeUnmount(() => {
  releaseTrap();
  if (opener?.isConnected) opener.focus();
});
</script>

<template>
  <div class="overlay" :data-testid="testid" @pointerdown.self="emit('close')" @keydown="onKeydown">
    <div ref="panel" class="panel vr-sheet" role="dialog" aria-modal="true" :aria-label="label" v-bind="$attrs">
      <BackBar v-if="backBar" class="vr-phone-only" :title="label" @back="emit('close')" />
      <div v-if="$slots.search" class="search">
        <Search :size="14" class="search-icon" />
        <slot name="search" />
      </div>
      <slot />
      <footer v-if="$slots.footer" class="footer vr-wide-only"><slot name="footer" /></footer>
    </div>
  </div>
</template>

<style scoped>
.overlay {
  position: fixed;
  inset: 0;
  z-index: var(--vr-z-overlay);
  display: flex;
  justify-content: center;
  padding-top: 70px;
  background: var(--vr-overlay);
}

.palette-enter-active {
  animation: vr-fade-in var(--vr-motion-overlay-in) var(--vr-motion-ease-standard) both;
}

.palette-enter-active .panel {
  animation: vr-overlay-in var(--vr-motion-overlay-in) var(--vr-motion-ease-standard) both;
}

.palette-leave-active {
  pointer-events: none;
  animation: vr-fade-out var(--vr-motion-overlay-out) var(--vr-motion-ease-accelerate) both;
}

.palette-leave-active .panel {
  animation: vr-overlay-out var(--vr-motion-overlay-out) var(--vr-motion-ease-accelerate) both;
}

.panel {
  align-self: flex-start;
  width: min(620px, 90%);
  overflow: hidden;
  background: var(--vr-color-surface-raised);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-xl);
  box-shadow: var(--vr-shadow-popover);
}

.search {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  height: 46px;
  box-sizing: border-box;
  padding: 0 var(--vr-space-4);
  border-bottom: 1px solid var(--vr-color-border);
}

.search-icon {
  flex: none;
  color: var(--vr-color-text-subtle);
}

.search > :slotted(input) {
  flex: 1;
  min-width: 0;
  box-sizing: border-box;
  font: inherit;
  padding: 0;
  font-size: var(--vr-font-size-sm);
  color: var(--vr-color-text);
  background: none;
  border: 0;
  box-shadow: none;
}

:slotted(ul) {
  max-height: 50vh;
  margin: 0;
  padding: var(--vr-space-1);
  overflow-y: auto;
  list-style: none;
}

.footer {
  padding: var(--vr-space-2) var(--vr-space-3);
  border-top: 1px solid var(--vr-color-border);
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-subtle);
  text-align: center;
}
</style>
