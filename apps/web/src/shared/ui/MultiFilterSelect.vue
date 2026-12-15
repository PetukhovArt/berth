<script setup lang="ts" generic="Value extends string">
import { computed } from 'vue';
import { VButton, VMultiSelect } from '@ui/kit';
import { t } from '../lib/i18n/i18n';

const props = defineProps<{
  options: { value: Value; label: string; disabled?: boolean }[];
  filter?: boolean;
  placeholder?: string;
}>();
const model = defineModel<Value[]>({ required: true });
const available = computed(() => [...new Set(props.options.filter((option) => !option.disabled).map((option) => option.value))]);
const allSelected = computed(() => available.value.length > 0 && available.value.every((value) => model.value.includes(value)));

function toggleAll() {
  model.value = allSelected.value
    ? model.value.filter((value) => !available.value.includes(value))
    : [...new Set([...model.value, ...available.value])];
}
</script>

<template>
  <VMultiSelect
    v-model="model"
    :options="options"
    :filter="filter"
    :filter-placeholder="t('common.kit.filterPlaceholder')"
    :placeholder="placeholder"
    option-label="label"
    option-value="value"
    option-disabled="disabled"
    :max-selected-labels="1"
    :selected-items-label="t('common.kit.selectionMessage')"
    :show-toggle-all="false"
    append-to="self"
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
