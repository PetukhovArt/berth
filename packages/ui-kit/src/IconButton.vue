<script setup lang="ts">
import { VButton } from './Button';
import type { TooltipOptions } from 'primevue/tooltip';
import { vTooltip } from './Tooltip';

defineProps<{ label: string; tip?: string | TooltipOptions }>();
</script>

<template>
  <VButton v-tooltip="tip ?? label" text severity="secondary" size="small" :aria-label="label">
    <template v-for="(_, name) in $slots" :key="name" #[name]="slotProps"><slot :name="name" v-bind="slotProps ?? {}" /></template>
  </VButton>
</template>
