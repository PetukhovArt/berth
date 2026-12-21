<script setup lang="ts">
import { AudioLines, Mic, Radio } from '../../../shared/ui/icons';
import { VButton, useIsPhone, vTooltip } from '../../../shared/ui/kit';

defineProps<{ label: string; caption?: string; dictation?: boolean; disabled?: boolean; reason?: string }>();
const phone = useIsPhone();
const emit = defineEmits<{ activate: [] }>();
</script>

<template>
  <VButton v-tooltip="reason || label" class="talk vr-compact-icon" type="button" text severity="secondary" size="small"
    :disabled="disabled" :aria-disabled="reason ? true : undefined" :aria-label="label" :label="caption" :aria-pressed="dictation ? undefined : false"
    @click="emit('activate')">
    <template #icon><Mic v-if="dictation" :size="14" /><AudioLines v-else-if="phone" :size="21" /><Radio v-else :size="14" /></template>
  </VButton>
</template>
