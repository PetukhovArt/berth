<script setup lang="ts" generic="Value extends string">
import { computed } from 'vue';
import { VButton, VMultiSelect } from '@ui/kit';
import { t } from '../lib/i18n/i18n';

const props = defineProps<{
  options: { value: Value; label: string; disabled?: boolean; group?: string }[];
  filter?: boolean;
  placeholder?: string;
  appendTo?: 'self' | 'body';
  grouped?: boolean;
}>();
const model = defineModel<Value[]>({ required: true });
const available = computed(() => [...new Set(props.options.filter((option) => !option.disabled).map((option) => option.value))]);
const allSelected = computed(() => available.value.length > 0 && available.value.every((value) => model.value.includes(value)));
const groupedOptions = computed(() => {
  const groups = new Map<string, { label: string; items: typeof props.options }>();
  for (const option of props.options) {
    const label = option.group ?? '';
    const group = groups.get(label) ?? { label, items: [] };
    group.items.push(option);
    groups.set(label, group);
  }
  return [...groups.values()];
});

function toggleAll() {
  model.value = allSelected.value
    ? model.value.filter((value) => !available.value.includes(value))
    : [...new Set([...model.value, ...available.value])];
}
</script>

<template>
  <VMultiSelect
    v-model="model"
    :options="grouped ? groupedOptions : options"
    :option-group-label="grouped ? 'label' : undefined"
    :option-group-children="grouped ? 'items' : undefined"
    :filter="filter"
    :filter-placeholder="t('common.kit.filterPlaceholder')"
    :placeholder="placeholder"
    option-label="label"
    option-value="value"
    option-disabled="disabled"
    :max-selected-labels="1"
    :selected-items-label="t('common.kit.selectionMessage')"
    :show-toggle-all="false"
    :append-to="appendTo ?? 'self'"
  >
    <template #footer>
      <div v-if="available.length" class="bulk">
        <VButton
          type="button"
          text
          severity="secondary"
          size="small"
          :label="t(allSelected ? 'common.kit.clearSelectionAction' : 'common.kit.selectAllAction')"
          data-testid="multi-select-toggle-all"
          @click.stop="toggleAll"
        />
      </div>
    </template>
  </VMultiSelect>
</template>

<style scoped>
.bulk {
  display: flex;
  padding: var(--vr-space-1);
  border-top: 1px solid var(--vr-color-border);
}
</style>
