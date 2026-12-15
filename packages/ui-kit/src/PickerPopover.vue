<script setup lang="ts">
import { onBeforeUnmount, useTemplateRef } from 'vue';
import Popover from 'primevue/popover';

withDefaults(defineProps<{ wide?: boolean; contentTestId?: string }>(), { wide: false });
const menu = useTemplateRef<InstanceType<typeof Popover>>('menu');
const content = useTemplateRef<HTMLElement>('content');
let anchor: HTMLElement | null = null;

function toggle(event: Event) {
  anchor = event.currentTarget instanceof HTMLElement ? event.currentTarget : null;
  menu.value?.toggle(event);
}

function hide() {
  const restore = content.value?.contains(document.activeElement);
  menu.value?.hide();
  if (restore) anchor?.focus();
}

function focusOptions() {
  anchor?.setAttribute('aria-expanded', 'true');
  content.value?.querySelector<HTMLElement>('.p-listbox-filter, [role="listbox"][tabindex]')?.focus();
}

function markClosed() {
  anchor?.setAttribute('aria-expanded', 'false');
}
onBeforeUnmount(markClosed);

defineExpose({ toggle, hide });
</script>

<template>
  <Popover ref="menu" class="vr-compact-select-overlay" @show="focusOptions" @hide="markClosed">
    <div ref="content" class="vr-picker-content" :class="{ 'vr-picker-wide': wide }" :data-testid="contentTestId">
      <slot />
    </div>
  </Popover>
</template>
