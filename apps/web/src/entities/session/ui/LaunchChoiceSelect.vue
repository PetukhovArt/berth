<script setup lang="ts">
import { computed } from 'vue';
import { VSelect } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { useLaunchChoices } from '../model/launchChoices';

const HARNESS_DEFAULT = 'berth:harness-default';

const props = defineProps<{
  harness: string | null;
  fallbackHarness?: string | null;
  field: 'model' | 'effort';
  model?: string | null;
  explicitCliDefault?: boolean;
  inputId?: string;
  ariaDescribedby?: string;
}>();
const value = defineModel<string | null>({ required: true });

const choices = useLaunchChoices(() => props.harness, () => props.fallbackHarness ?? null);
const chosenModel = computed(() => props.model?.trim() || null);
const known = computed(() => (props.field === 'model' ? choices.defaultModel.value : choices.defaultEffortFor(chosenModel.value)));
const effortLabel = (effort: string) => effort.toLowerCase() === 'xhigh' ? 'xHigh' : effort;
const options = computed(() => {
  const listed = props.field === 'model' ? choices.models.value.map((entry) => ({ value: entry.value, label: entry.label })) : choices.effortsFor(chosenModel.value).map((entry) => ({ value: effortLabel(entry), label: effortLabel(entry) }));
  const value = props.field === 'effort' && known.value ? effortLabel(known.value) : known.value;
  const label = props.explicitCliDefault
    ? value ? t('agents.launchChoice.cliDefaultIs', { value }) : t('agents.launchChoice.cliDefault')
    : value ? t('agents.launchChoice.defaultIs', { value }) : t('agents.launchChoice.default');
  return [{ value: HARNESS_DEFAULT, label }, ...listed];
});
const shown = computed(() => {
  const text = value.value?.trim();
  return text && props.field === 'effort' ? effortLabel(text) : text || null;
});

function pick(next: unknown) {
  const text = typeof next === 'string' ? next : '';
  const effort = props.field === 'effort'
    ? choices.effortsFor(chosenModel.value).find((entry) => effortLabel(entry) === text)
    : undefined;
  value.value = text === HARNESS_DEFAULT ? '' : effort ?? text;
}
</script>

<template>
  <VSelect
    :model-value="shown"
    :placeholder="options[0]?.label"
    :options="options"
    option-label="label"
    option-value="value"
    editable
    :input-id="inputId"
    :aria-label="inputId ? undefined : t(`agents.launchChoice.${field}`)"
    :pt="ariaDescribedby ? { label: { 'aria-describedby': ariaDescribedby } } : undefined"
    @update:model-value="pick"
  />
</template>
