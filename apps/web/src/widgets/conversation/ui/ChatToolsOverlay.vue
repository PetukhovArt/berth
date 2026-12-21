<script setup lang="ts">
import { shallowRef, useTemplateRef } from 'vue';
import { useIsPhone, VPickerPopover, VPopover } from '../../../shared/ui/kit';
import PhoneSheet from '../../../shared/ui/PhoneSheet.vue';

defineProps<{ label: string; picker?: boolean }>();
const emit = defineEmits<{ show: []; hide: [] }>();
const phone = useIsPhone();
const visible = shallowRef(false);
const popup = useTemplateRef<InstanceType<typeof VPopover>>('popup');
const options = useTemplateRef<InstanceType<typeof VPickerPopover>>('options');

function show(event: Event, anchor?: HTMLElement) {
  if (phone.value) visible.value = true;
  else popup.value?.show(event, anchor);
}
function hide() {
  visible.value = false;
  options.value?.hide();
  popup.value?.hide();
}
function toggle(event: Event) {
  if (phone.value) {
    if (event.currentTarget instanceof HTMLElement) event.currentTarget.focus({ preventScroll: true });
    visible.value = !visible.value;
  } else if (options.value) options.value.toggle(event);
  else popup.value?.toggle(event);
}
defineExpose({ show, hide, toggle });
</script>

<template>
  <PhoneSheet v-if="phone" v-model="visible" :label="label" @show="emit('show')" @hide="emit('hide')">
    <slot />
  </PhoneSheet>
  <VPickerPopover v-else-if="picker" ref="options" @show="emit('show')" @hide="emit('hide')">
    <slot />
  </VPickerPopover>
  <VPopover v-else ref="popup" :pt="{ content: { style: { padding: 'var(--vr-space-2)' } } }" :aria-label="label" @show="emit('show')" @hide="emit('hide')">
    <slot />
  </VPopover>
</template>
