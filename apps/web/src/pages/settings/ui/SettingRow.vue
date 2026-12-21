<script setup lang="ts">
import { computed, shallowRef, watch } from 'vue';
import { RotateCcw } from '../../../shared/ui/icons';
import { VInputText, VSelect, VToggleSwitch, vTooltip, VIconButton } from '../../../shared/ui/kit';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import LanguageSwitch from '../../../shared/ui/LanguageSwitch.vue';
import SettingField from '../../../shared/ui/SettingField.vue';
import { LaunchChoiceSelect } from '../../../entities/session';
import { SETTINGS, type SettingKey } from '../../../shared/config/settings/schema';
import { useSettings } from '../../../shared/config/settings/store';

const props = defineProps<{ settingKey: SettingKey }>();

const { t } = useI18n();
const { values, set, reset, isModified } = useSettings();
const def = computed(() => SETTINGS[props.settingKey]);
const value = computed(() => values.value[props.settingKey]);
const modified = computed(() => isModified(props.settingKey));
const display = (next: unknown) =>
  typeof next === 'object' && next !== null
    ? Object.entries(next)
        .map(([key, item]) => `${key}=${String(item)}`)
        .join(', ')
    : String(next);
const draft = shallowRef(display(value.value));

function parseMap(text: string): Record<string, string> {
  const pairs = text.split(/[,;\n]/).flatMap((part) => {
    const at = part.indexOf('=');
    const key = part.slice(0, at).trim();
    const item = part.slice(at + 1).trim();
    return at > 0 && key && item ? [[key, item] as const] : [];
  });
  return Object.fromEntries(pairs);
}
const placeholder = computed(() => ('placeholder' in def.value && def.value.placeholder ? t(def.value.placeholder) : undefined));
const testId = computed(() => `setting-${props.settingKey}`);
const options = computed(() => (def.value.type === 'enum' ? def.value.options.map((option) => ({ value: option.value, label: t(option.label) })) : []));

watch(value, (next) => {
  draft.value = display(next);
});

function commit() {
  const parsed = def.value.type === 'number' ? (draft.value.trim() === '' ? NaN : Number(draft.value)) : def.value.type === 'map' ? parseMap(draft.value) : draft.value;
  if (typeof parsed === 'number' && Number.isNaN(parsed)) {
    draft.value = display(value.value);
    return;
  }
  set(props.settingKey, parsed);
  draft.value = display(values.value[props.settingKey]);
}
</script>

<template>
  <SettingField class="row" :label="t(def.label)" :details="t(def.description)" :field-id="testId" :setting-key="settingKey" :data-modified="modified" :data-testid="`setting-row-${settingKey}`">
    <VToggleSwitch v-if="def.type === 'boolean'" class="toggle" :input-id="testId" :model-value="value === true" :data-testid="testId" @update:model-value="set(settingKey, $event)" />
    <LanguageSwitch v-else-if="settingKey === 'ui.language'" :input-id="testId" />
    <LaunchChoiceSelect
      v-else-if="settingKey === 'sessions.default_model' || settingKey === 'sessions.default_effort'"
      :model-value="String(value)"
      :harness="values['sessions.default_kind']"
      :field="settingKey === 'sessions.default_model' ? 'model' : 'effort'"
      :model="values['sessions.default_model']"
      :input-id="testId"
      :data-testid="testId"
      @update:model-value="set(settingKey, $event ?? '')"
    />
    <VSelect
      v-else-if="def.type === 'enum'"
      :model-value="value"
      :options="options"
      option-label="label"
      option-value="value"
      :input-id="testId"
      :aria-label="t(def.label)"
      :data-testid="testId"
      @update:model-value="set(settingKey, $event)"
    />
    <VInputText
      v-else-if="def.type === 'number'"
      v-model="draft"
      type="number"
      class="vr-outline-field"
      :min="def.min"
      :max="def.max"
      :step="def.step"
      :id="testId"
      :data-testid="testId"
      @change="commit"
    />
    <VInputText v-else v-model="draft" class="vr-outline-field" :placeholder="placeholder" :id="testId" :data-testid="testId" @change="commit" />
    <VIconButton
      v-if="modified"
      :tip="t('settings.resetTitle')"
      class="reset"
      :label="t('settings.resetLabel')"
      :data-testid="`setting-reset-${settingKey}`"
      @click="reset(settingKey)"
    >
      <template #icon><RotateCcw :size="14" /></template>
    </VIconButton>
  </SettingField>
</template>

<style scoped>
.row :deep(.control) > :first-child {
  flex: 1;
  min-width: 0;
}

.row :deep(.control) > .toggle,
.reset {
  flex: none;
}
</style>
