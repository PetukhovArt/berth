<script setup lang="ts">
import SettingLabel from '../../../shared/ui/SettingLabel.vue';
import { onMounted, shallowRef } from 'vue';
import { Plus, X } from '../../../shared/ui/icons';
import { VButton, VInputText, VMessage } from '../../../shared/ui/kit';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { invoke } from '../../../bridge';
import { describeError, type ModelRate } from '../../../entities/session';

type RateRow = { prefix: string; input: string; output: string; cache: Omit<ModelRate, 'input' | 'output'> };

const { t } = useI18n();
const rows = shallowRef<RateRow[]>([]);
const loaded = shallowRef(false);
const busy = shallowRef(false);
const failure = shallowRef<string | null>(null);
const saved = shallowRef(false);

onMounted(async () => {
  try {
    const rates = await invoke<Record<string, ModelRate>>('berth_model_rates_read');
    rows.value = Object.entries(rates).map(([prefix, rate]) => ({ prefix, input: String(rate.input), output: String(rate.output), cache: { cache_read: rate.cache_read, cache_write_5m: rate.cache_write_5m, cache_write_1h: rate.cache_write_1h } }));
  } catch (error) {
    failure.value = describeError(error);
  } finally {
    loaded.value = true;
  }
});

function edit(index: number, patch: Partial<RateRow>) {
  rows.value = rows.value.map((row, i) => (i === index ? { ...row, ...patch } : row));
  saved.value = false;
}

function add() {
  rows.value = [...rows.value, { prefix: '', input: '', output: '', cache: {} }];
  saved.value = false;
}

function remove(index: number) {
  rows.value = rows.value.filter((_, i) => i !== index);
  saved.value = false;
}

async function save() {
  const value = Object.fromEntries(
    rows.value.flatMap((row): [string, ModelRate][] => {
      const input = Number(row.input);
      const output = Number(row.output);
      return row.prefix.trim() && row.input.trim() && row.output.trim() && Number.isFinite(input) && Number.isFinite(output) ? [[row.prefix.trim(), { ...row.cache, input, output }]] : [];
    }),
  );
  busy.value = true;
  failure.value = null;
  try {
    await invoke<void>('berth_model_rates_write', { value });
    saved.value = true;
  } catch (error) {
    failure.value = describeError(error);
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <div class="row vr-field" data-testid="model-rates">
    <div class="meta">
      <SettingLabel :label="t('access.rates.label')" :details="t('access.rates.description')" />
      <p v-if="loaded && !rows.length" class="description" data-testid="model-rates-empty">{{ t('access.rates.empty') }}</p>
      <div v-for="(row, index) in rows" :key="index" class="rate" :data-testid="`model-rates-row-${index}`">
        <VInputText :model-value="row.prefix" class="prefix" :aria-label="t('access.settings.ratePrefix')" :placeholder="t('access.settings.ratePrefix')" @update:model-value="edit(index, { prefix: String($event ?? '') })" />
        <VInputText :model-value="row.input" class="num" inputmode="decimal" :aria-label="t('access.settings.rateInput')" :placeholder="t('access.settings.rateInput')" @update:model-value="edit(index, { input: String($event ?? '') })" />
        <VInputText :model-value="row.output" class="num" inputmode="decimal" :aria-label="t('access.settings.rateOutput')" :placeholder="t('access.settings.rateOutput')" @update:model-value="edit(index, { output: String($event ?? '') })" />
        <VButton severity="secondary" text size="small" :aria-label="t('access.settings.rateRemove')" @click="remove(index)">
          <template #icon><X :size="14" /></template>
        </VButton>
      </div>
      <VMessage v-if="failure" severity="error" size="small" data-testid="model-rates-error">{{ failure }}</VMessage>
      <div class="actions">
        <VButton :label="t('access.settings.rateAdd')" size="small" severity="secondary" text :disabled="!loaded" data-testid="model-rates-add" @click="add">
          <template #icon><Plus :size="14" /></template>
        </VButton>
        <VButton :label="saved ? t('access.rates.saved') : t('access.settings.save')" size="small" severity="secondary" :loading="busy" :disabled="!loaded || busy" data-testid="model-rates-save" @click="save" />
      </div>
    </div>
  </div>
</template>

<style scoped>
.row {
  padding: var(--vr-space-2) 0;
  border-bottom: 1px solid var(--vr-color-border);
}

.meta {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
  min-width: 0;
}

.label {
  font-weight: 600;
}

.description {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.rate {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
}

.prefix {
  flex: 1;
  min-width: 0;
  font-family: var(--vr-font-mono);
}

.num {
  width: 6rem;
}

.actions {
  display: flex;
  gap: var(--vr-space-2);
}
</style>
