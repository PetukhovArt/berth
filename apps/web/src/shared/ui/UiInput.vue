<script setup lang="ts">
import { useTemplateRef } from 'vue';
import { VInputText } from './kit';

const model = defineModel<string>();
const el = useTemplateRef<{ $el: HTMLInputElement }>('el');

defineExpose({ focus: () => el.value?.$el.focus() });
</script>

<template>
  <VInputText ref="el" v-model="model" />
</template>
