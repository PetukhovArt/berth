<script setup lang="ts">
import { computed } from 'vue';
import { filterOf, FILTER_OPS, flatFilter, type FilterJoin, type FilterRow } from '../../../entities/rule';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { Plus, Trash2 } from '../../../shared/ui/icons';
import { VButton, VCheckbox, VInputText, VSelect, VSelectButton, vTooltip, VIconButton } from '../../../shared/ui/kit';

const props = defineProps<{ filter: unknown; label: string; errors?: readonly string[]; required?: boolean; disabled?: boolean; testId: string }>();
const emit = defineEmits<{ change: [filter: unknown] }>();
const { t } = useI18n();

const flat = computed(() => flatFilter(props.filter));
const joinOptions = computed(() => [
  { value: 'all', label: t('rules.edit.filter.all'), title: t('rules.edit.filter.allTitle') },
  { value: 'any', label: t('rules.edit.filter.any'), title: t('rules.edit.filter.anyTitle') },
]);
const ops = FILTER_OPS.map((op) => ({ value: op, label: op }));

const plain = (text: string) => /^[\w./-]+$/.test(text);
function flow(value: unknown): string {
  if (Array.isArray(value)) return `[${value.map(flow).join(', ')}]`;
  if (value && typeof value === 'object') return `{ ${Object.entries(value).map(([key, item]) => `${key}: ${flow(item)}`).join(', ')} }`;
  return typeof value === 'string' && plain(value) ? value : JSON.stringify(value);
}
const deep = computed(() => (flat.value ? '' : flow(props.filter)));

function write(join: FilterJoin, rows: FilterRow[]) {
  if (props.disabled) return;
  const next = filterOf({ join, rows });
  emit('change', next ?? (props.required ? { all: [] } : undefined));
}

function setRow(index: number, patch: Partial<FilterRow>) {
  const current = flat.value;
  if (!current) return;
  write(
    current.join,
    current.rows.map((row, at) => (at === index ? { ...row, ...patch } : row)),
  );
}

function addRow() {
  const current = flat.value;
  if (current) write(current.join, [...current.rows, { path: '', op: 'eq', value: '', not: false }]);
}

function removeRow(index: number) {
  const current = flat.value;
  if (current) write(current.join, current.rows.filter((_, at) => at !== index));
}

function setJoin(join: string | string[] | null) {
  const current = flat.value;
  if (current && (join === 'all' || join === 'any')) write(join, current.rows);
}

const typed = (event: Event) => (event.target as HTMLInputElement).value;
</script>

<template>
  <div class="filter" :data-testid="testId">
    <div class="head">
      <span class="label">{{ label }}</span>
      <span class="spacer" />
      <VSelectButton v-if="flat && flat.rows.length > 1" :model-value="flat.join" :options="joinOptions" :label="t('rules.edit.filter.join')" :disabled="disabled" :data-testid="`${testId}-join`" @update:model-value="setJoin" />
    </div>
    <template v-if="flat">
      <div v-for="(row, index) in flat.rows" :key="index" class="row" data-testid="rule-filter-row">
        <VInputText :model-value="row.path" class="mono path" :placeholder="t('rules.edit.filter.path')" :aria-label="t('rules.edit.filter.path')" :disabled="disabled" data-testid="rule-filter-path" @change="setRow(index, { path: typed($event) })" />
        <VSelect :model-value="row.op" class="op" :options="ops" option-label="label" option-value="value" :aria-label="t('rules.edit.filter.op')" :disabled="disabled" data-testid="rule-filter-op" @update:model-value="setRow(index, { op: $event })" />
        <VInputText v-if="row.op !== 'exists'" :model-value="row.value" class="mono value" :placeholder="t('rules.edit.filter.value')" :aria-label="t('rules.edit.filter.value')" :disabled="disabled" data-testid="rule-filter-value" @change="setRow(index, { value: typed($event) })" />
        <VCheckbox :model-value="row.not" :label="t('rules.edit.filter.not')" :disabled="disabled" data-testid="rule-filter-not" @update:model-value="setRow(index, { not: $event === true })" />
        <VIconButton :label="t('rules.edit.filter.remove')" :disabled="disabled" data-testid="rule-filter-remove" @click="removeRow(index)">
          <template #icon><Trash2 :size="14" /></template>
        </VIconButton>
      </div>
      <VButton class="add" text size="small" :label="t('rules.edit.filter.add')" :disabled="disabled" data-testid="rule-filter-add" @click="addRow">
        <template #icon><Plus :size="12" /></template>
      </VButton>
    </template>
    <template v-else>
      <p class="muted" data-testid="rule-filter-deep">{{ t('rules.edit.filter.deep') }}</p>
      <pre class="yaml">{{ deep }}</pre>
    </template>
    <p v-for="(error, index) in errors" :key="index" class="error" role="alert" data-testid="rule-field-error">{{ error }}</p>
  </div>
</template>

<style scoped>
.filter {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding: var(--vr-space-2);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-lg);
}

.head {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  min-height: 28px;
}

.label {
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
  font-weight: 500;
}

.spacer {
  flex: 1;
}

.row {
  display: flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
}

.path,
.value {
  flex: 1;
  min-width: 0;
}

.op {
  flex: none;
  width: 6em;
}

.mono {
  font-family: var(--vr-font-mono);
}

.add {
  align-self: flex-start;
}

.muted {
  margin: 0;
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
  line-height: 1.4;
}

.yaml {
  margin: 0;
  overflow: auto;
  padding: 6px var(--vr-space-2);
  border-radius: var(--vr-radius-md);
  background: var(--vr-color-surface-sunken);
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-note);
  white-space: pre-wrap;
}

.error {
  margin: 0;
  color: var(--vr-status-crashed);
  font-size: var(--vr-font-size-xs);
}
</style>
