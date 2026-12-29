<script setup lang="ts">
import { computed, ref } from 'vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { VCheckbox, VInputText, VMultiSelect, VSelect, VTextarea } from '../../../shared/ui/kit';
import type { Stage, When } from '../model/blueprint';
import { reportOptions } from '../model/blueprintReports';

const props = defineProps<{ condition: When; stages: string[]; current?: string; reports: Stage[]; library: Stage[] }>();
const manual = ref(false);
const fields = computed(() => {
  const stage = props.reports.find(item => item.id === (props.condition.stage ?? props.current));
  return reportOptions(stage, props.library, props.reports);
});
const values = computed(() => [...new Set([...fields.value.get(props.condition.field) ?? [], ...props.condition.in].filter(Boolean))]);
function field(value: string) {
  if (value === props.condition.field) return;
  props.condition.field = value;
  props.condition.in = [];
}
</script>

<template>
  <label class="vr-form-field">
    <span>{{ t('factory.inspector.reportFrom') }}</span>
    <VSelect :model-value="condition.stage" :options="stages" :placeholder="current" :show-clear="!!current"
      :aria-label="t('factory.inspector.reportFrom')" @update:model-value="condition.stage = $event || undefined" />
  </label>
  <label class="vr-form-field">
    <span>{{ t('factory.inspector.field') }}</span>
    <VInputText v-if="manual" v-model="condition.field" required placeholder="status" data-testid="factory-condition-field" />
    <VSelect v-else :model-value="condition.field" :options="[...new Set([...fields.keys(), condition.field].filter(Boolean))]"
      :aria-label="t('factory.inspector.field')" data-testid="factory-condition-field" @update:model-value="field" />
  </label>
  <label class="vr-form-field">
    <span>{{ t(manual ? 'factory.inspector.values' : 'factory.inspector.matches') }}</span>
    <VTextarea v-if="manual" :model-value="condition.in.join('\n')" rows="2" required data-testid="factory-condition-values"
      @update:model-value="condition.in = ($event ?? '').split('\n')" @blur="condition.in = condition.in.filter(Boolean)" />
    <VMultiSelect v-else :model-value="condition.in.filter(Boolean)" :options="values" :show-toggle-all="false"
      :aria-label="t('factory.inspector.matches')" data-testid="factory-condition-values" @update:model-value="condition.in = $event" />
  </label>
  <label>
    <VCheckbox v-model="manual" binary :aria-label="t('factory.inspector.custom')" />
    {{ t('factory.inspector.custom') }}
  </label>
</template>
