<script setup lang="ts">
import { shallowRef, useTemplateRef } from 'vue';
import { useIsPhone, VPopover } from '../../../shared/ui/kit';
import PhoneSheet from '../../../shared/ui/PhoneSheet.vue';

defineProps<{ label: string }>();
const emit = defineEmits<{ show: []; hide: [] }>();
const phone = useIsPhone();
const visible = shallowRef(false);
const popup = useTemplateRef<InstanceType<typeof VPopover>>('popup');

function show(event: Event, anchor?: HTMLElement) {
  if (phone.value) visible.value = true;
  else popup.value?.show(event, anchor);
}
function hide() {
  visible.value = false;
  popup.value?.hide();
}
function toggle(event: Event) {
  if (phone.value) visible.value = !visible.value;
  else popup.value?.toggle(event);
}
defineExpose({ show, hide, toggle });
</script>

<template>
  <PhoneSheet v-if="phone" v-model="visible" :label="label" @show="emit('show')" @hide="emit('hide')">
    <slot />
  </PhoneSheet>
  <VPopover v-else ref="popup" :pt="{ content: { style: { padding: 'var(--vr-space-2)' } } }" :aria-label="label" @show="emit('show')" @hide="emit('hide')">
    <slot />
  </VPopover>
</template>
