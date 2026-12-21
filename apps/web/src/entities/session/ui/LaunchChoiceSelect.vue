<script setup lang="ts">
import { computed } from 'vue';
import { VSelect } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { useLaunchChoices } from '../model/launchChoices';

const HARNESS_DEFAULT = 'berth:harness-default';

const props = defineProps<{ harness: string | null; fallbackHarness?: string | null; field: 'model' | 'effort'; model?: string | null }>();
const value = defineModel<string | null>({ required: true });

const choices = useLaunchChoices(() => props.harness, () => props.fallbackHarness ?? null);
const chosenModel = computed(() => props.model?.trim() || null);
const known = computed(() => (props.field === 'model' ? choices.defaultModel.value : choices.defaultEffortFor(chosenModel.value)));
const options = computed(() => {
  const listed = props.field === 'model' ? choices.models.value.map((entry) => ({ value: entry.value, label: entry.label })) : choices.effortsFor(chosenModel.value).map((entry) => ({ value: entry, label: entry }));
  return [{ value: HARNESS_DEFAULT, label: known.value ? t('agents.launchChoice.defaultIs', { value: known.value }) : t('agents.launchChoice.default') }, ...listed];
});
const shown = computed(() => value.value?.trim() || null);

function pick(next: unknown) {
  const text = typeof next === 'string' ? next : '';
  value.value = text === HARNESS_DEFAULT ? '' : text;
}
</script>

<template>
  <VSelect :model-value="shown" :placeholder="options[0]?.label" :options="options" option-label="label" option-value="value" editable :aria-label="t(`agents.launchChoice.${field}`)" @update:model-value="pick" />
</template>
