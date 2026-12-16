<script setup lang="ts">
import { computed, onBeforeUnmount, ref, useTemplateRef } from 'vue';
import Listbox from 'primevue/listbox';
import { FILTER_FROM_OPTIONS, highlight, selectFilterTexts } from './optionFilter';

type Option = { value: string; label: string; disabled?: boolean };
type OptionGroup = { label: string; options: Option[] };

const props = withDefaults(defineProps<{ options?: Option[]; groups?: OptionGroup[]; label: string; filter?: boolean; multiple?: boolean; allowEmpty?: boolean; flat?: boolean; fill?: boolean; focusOnOpen?: boolean; testId?: string }>(), { filter: undefined });
const listbox = useTemplateRef<{ $el: HTMLElement }>('listbox');
const previousFocus = props.focusOnOpen ? document.activeElement : null;
const model = defineModel<string | string[] | null>({ default: null });
const query = ref('');
const remount = ref(0);
const filtered = computed(() => props.filter ?? (props.groups?.reduce((count, group) => count + group.options.length, 0) ?? props.options?.length ?? 0) >= FILTER_FROM_OPTIONS);

onBeforeUnmount(() => {
  if (!(previousFocus instanceof HTMLElement) || !previousFocus.isConnected) return;
  const dialog = listbox.value?.$el.closest('[role="dialog"]');
  if (!dialog?.contains(document.activeElement)) return;
  queueMicrotask(() => {
    if (previousFocus.isConnected && (document.activeElement === document.body || dialog.contains(document.activeElement))) {
      previousFocus.focus({ preventScroll: true });
    }
  });
});

function onUpdate(value: string | string[] | null) {
  if (value === null && !props.multiple && !props.allowEmpty) {
    remount.value += 1;
    return;
  }
  model.value = value;
}
</script>

<template>
  <Listbox
    ref="listbox"
    :key="remount"
    :model-value="model"
    class="vr-listbox"
    :class="{ 'vr-listbox-flat': flat, 'vr-listbox-fill': fill }"
    :options="groups ?? options"
    :option-group-label="groups ? 'label' : undefined"
    :option-group-children="groups ? 'options' : undefined"
    option-label="label"
    option-value="value"
    option-disabled="disabled"
    :multiple="multiple"
    :meta-key-selection="!multiple"
    :filter="filtered"
    :pt="focusOnOpen ? (filtered ? { pcFilter: { root: { autofocus: true } } } : { list: { autofocus: true } }) : undefined"
    :filter-placeholder="selectFilterTexts.placeholder"
    :aria-label="label"
    :scroll-height="fill ? 'none' : '16rem'"
    @update:model-value="onUpdate"
    @filter="query = $event.value"
  >
    <template #optiongroup="{ option }">
      <span v-if="option.label">{{ option.label }}</span>
      <span v-else class="vr-listbox-empty-group" />
    </template>
    <template #option="{ option }">
      <span class="vr-listbox-option" :data-testid="testId ? `${testId}-${option.value}` : undefined">
        <slot name="option" :option="option">
          <component :is="() => (filtered && query ? highlight(option.label, query) : option.label)" />
        </slot>
      </span>
    </template>
  </Listbox>
</template>
