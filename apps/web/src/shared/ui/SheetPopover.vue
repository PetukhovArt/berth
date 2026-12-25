<script setup lang="ts">
import { shallowRef, useTemplateRef } from 'vue';
import { useIsPhone, VPopover } from './kit';
import PhoneSheet from './PhoneSheet.vue';

defineProps<{ label: string; title?: string; subtitle?: string; closeTestid?: string; sheetTestid?: string }>();
const emit = defineEmits<{ show: []; hide: []; 'after-hide': [] }>();
const phone = useIsPhone();
const open = shallowRef(false);
const popover = useTemplateRef<InstanceType<typeof VPopover>>('popover');

function show(event: Event, target?: HTMLElement) {
  if (phone.value) open.value = true;
  else popover.value?.show(event, target);
}

function toggle(event: Event) {
  if (phone.value) open.value = !open.value;
  else popover.value?.toggle(event);
}

function hide() {
  open.value = false;
  popover.value?.hide();
}

defineExpose({ show, toggle, hide });
</script>

<template>
  <PhoneSheet
    v-if="phone"
    v-model="open"
    :label="label"
    :title="title"
    :subtitle="subtitle"
    :close-testid="closeTestid"
    :data-testid="sheetTestid"
    @show="emit('show')"
    @hide="emit('hide')"
    @after-hide="emit('after-hide')"
  >
    <template #header-actions><slot name="header-actions" /></template>
    <slot />
  </PhoneSheet>
  <VPopover v-else ref="popover" @show="emit('show')" @hide="emit('hide')">
    <slot />
  </VPopover>
</template>
