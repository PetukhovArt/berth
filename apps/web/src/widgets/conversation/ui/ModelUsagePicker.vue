<script setup lang="ts">
import { useTemplateRef } from 'vue';
import { ModelEffortPicker, type AcpConfigOption } from '../../../entities/session';
import { hasReportedLimit, type LimitWindow } from '../../../entities/subscription-limits';
import PickerSubscriptionUsage from './PickerSubscriptionUsage.vue';

const props = defineProps<{
  modelOption: AcpConfigOption;
  effortOption?: AcpConfigOption;
  orchestratorPlannerOption?: AcpConfigOption;
  orchestratorExecutorOption?: AcpConfigOption;
  provider?: string | null;
  providerLabel?: string;
  limits: readonly LimitWindow[];
  phone?: boolean;
  narrow?: boolean;
}>();

const emit = defineEmits<{
  pickModelEffort: [modelValue: string, effortValue?: string];
  pickEffort: [effortValue: string];
  pickOption: [id: string, value: string];
}>();

const picker = useTemplateRef<InstanceType<typeof ModelEffortPicker>>('picker');
defineExpose({
  open: () => picker.value?.open(),
  openEffort: () => picker.value?.openEffort(),
  openUsage: () => picker.value?.openUsage() ?? false,
});
</script>

<template>
  <ModelEffortPicker ref="picker" trigger-testid="chat-model" :model-option="modelOption" :effort-option="effortOption"
    :orchestrator-planner-option="orchestratorPlannerOption" :orchestrator-executor-option="orchestratorExecutorOption"
    :provider="provider" :provider-label="providerLabel" :narrow="narrow" :phone="phone" :has-usage="props.limits.some(hasReportedLimit)"
    @pick-model-effort="(model, effort) => emit('pickModelEffort', model, effort)"
    @pick-effort="emit('pickEffort', $event)" @pick-option="(id, value) => emit('pickOption', id, value)">
    <template #usageSummary="{ modelLabel, size }"><PickerSubscriptionUsage :summary-size="size" :model-label="modelLabel" :limits="limits" /></template>
    <template #usage="{ modelLabel }"><PickerSubscriptionUsage :model-label="modelLabel" :limits="limits" /></template>
  </ModelEffortPicker>
</template>
