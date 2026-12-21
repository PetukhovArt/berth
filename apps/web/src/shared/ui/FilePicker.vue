<script setup lang="ts">
import { useTemplateRef } from 'vue';

const emit = defineEmits<{ pick: [files: File[]] }>();
const input = useTemplateRef<HTMLInputElement>('input');

defineExpose({ open: () => input.value?.click() });

function pick() {
  const field = input.value;
  if (!field?.files?.length) return;
  const files = Array.from(field.files);
  field.value = '';
  emit('pick', files);
}
</script>

<template>
  <input ref="input" type="file" hidden multiple @change="pick" />
</template>
