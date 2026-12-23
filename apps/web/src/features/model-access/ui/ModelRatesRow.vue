<script setup lang="ts">
import SettingLabel from '../../../shared/ui/SettingLabel.vue';
import { computed, onMounted, shallowRef } from 'vue';
import { Plus, X } from '../../../shared/ui/icons';
import { VButton, VInputText, VMessage, VIconButton } from '../../../shared/ui/kit';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { invoke } from '../../../bridge';
import { describeError, type ModelRate } from '../../../entities/session';

type RateRow = { prefix: string; input: string; output: string; cache: Omit<ModelRate, 'input' | 'output'> };
type RowValidation = {
  prefixInvalid: boolean;
  inputInvalid: boolean;
  outputInvalid: boolean;
  message: string | null;
  entry: [string, ModelRate] | null;
};

const DECIMAL_RATE = /^(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?$/i;

function parseRate(raw: string): number | null {
  const trimmed = raw.trim();
  if (!DECIMAL_RATE.test(trimmed)) return null;
  const parsed = Number(trimmed);
  return Number.isFinite(parsed) && parsed >= 0 ? parsed : null;
}

function toRow([prefix, rate]: [string, ModelRate]): RateRow {
  return {
    prefix,
    input: String(rate.input),
    output: String(rate.output),
    cache: { cache_read: rate.cache_read, cache_write_5m: rate.cache_write_5m, cache_write_1h: rate.cache_write_1h },
  };
}

const { t } = useI18n();
const rows = shallowRef<RateRow[]>([]);
const loaded = shallowRef(false);
const busy = shallowRef(false);
const failure = shallowRef<string | null>(null);
const saved = shallowRef(false);
let revision = 0;

const validations = computed<RowValidation[]>(() => {
  const counts = new Map<string, number>();
  for (const row of rows.value) {
    const prefix = row.prefix.trim();
    if (prefix) counts.set(prefix, (counts.get(prefix) ?? 0) + 1);
  }
  return rows.value.map((row) => {
    const prefix = row.prefix.trim();
    const prefixEmpty = !prefix;
    const prefixDuplicate = !prefixEmpty && (counts.get(prefix) ?? 0) > 1;
    const prefixInvalid = prefixEmpty || prefixDuplicate;
    const input = parseRate(row.input);
    const output = parseRate(row.output);
    const inputInvalid = input === null;
    const outputInvalid = output === null;
    const messages: string[] = [];
    if (prefixEmpty) messages.push(t('access.rates.prefixRequired'));
    else if (prefixDuplicate) messages.push(t('access.rates.prefixDuplicate', { prefix }));
    if (inputInvalid && outputInvalid) messages.push(t('access.rates.invalidRates'));
    else if (inputInvalid) messages.push(t('access.rates.invalidInput'));
    else if (outputInvalid) messages.push(t('access.rates.invalidOutput'));
    return {
      prefixInvalid,
      inputInvalid,
      outputInvalid,
      message: messages.length ? messages.join(' ') : null,
      entry: !prefixInvalid && input !== null && output !== null ? [prefix, { ...row.cache, input, output }] : null,
    };
  });
});

const hasErrors = computed(() => validations.value.some((item) => item.entry === null));

onMounted(async () => {
  try {
    const rates = await invoke<Record<string, ModelRate>>('berth_model_rates_read');
    if (revision === 0) rows.value = Object.entries(rates).map(toRow);
  } catch (error) {
    failure.value = describeError(error);
  } finally {
    loaded.value = true;
  }
});

function edit(index: number, patch: Partial<RateRow>) {
  revision += 1;
  rows.value = rows.value.map((row, i) => (i === index ? { ...row, ...patch } : row));
  saved.value = false;
}

function add() {
  revision += 1;
  rows.value = [...rows.value, { prefix: '', input: '', output: '', cache: {} }];
  saved.value = false;
}

function remove(index: number) {
  revision += 1;
  rows.value = rows.value.filter((_, i) => i !== index);
  saved.value = false;
}

async function save() {
  if (!loaded.value || busy.value) return;
  const entries: [string, ModelRate][] = [];
  for (const item of validations.value) {
    if (!item.entry) return;
    entries.push(item.entry);
  }
  const value = Object.fromEntries(entries);
  const saveRevision = revision;
  busy.value = true;
  failure.value = null;
  try {
    await invoke<void>('berth_model_rates_write', { value });
    if (revision === saveRevision) {
      rows.value = entries.map(toRow);
      saved.value = true;
    }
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
      <div v-for="(row, index) in rows" :key="index" class="rate-row" :data-testid="`model-rates-row-${index}`">
        <div class="rate">
          <VInputText
            :model-value="row.prefix"
            class="prefix"
            :disabled="busy"
            :invalid="validations[index]?.prefixInvalid"
            :aria-label="t('access.settings.ratePrefix')"
            :placeholder="t('access.settings.ratePrefix')"
            :data-testid="`model-rates-prefix-${index}`"
            @update:model-value="edit(index, { prefix: String($event ?? '') })"
          />
          <VInputText
            :model-value="row.input"
            class="num"
            inputmode="decimal"
            :disabled="busy"
            :invalid="validations[index]?.inputInvalid"
            :aria-label="t('access.settings.rateInput')"
            :placeholder="t('access.settings.rateInput')"
            :data-testid="`model-rates-input-${index}`"
            @update:model-value="edit(index, { input: String($event ?? '') })"
          />
          <VInputText
            :model-value="row.output"
            class="num"
            inputmode="decimal"
            :disabled="busy"
            :invalid="validations[index]?.outputInvalid"
            :aria-label="t('access.settings.rateOutput')"
            :placeholder="t('access.settings.rateOutput')"
            :data-testid="`model-rates-output-${index}`"
            @update:model-value="edit(index, { output: String($event ?? '') })"
          />
          <VIconButton :label="t('access.settings.rateRemove')" :disabled="busy" :data-testid="`model-rates-remove-${index}`" @click="remove(index)">
            <template #icon><X :size="14" /></template>
          </VIconButton>
        </div>
        <VMessage v-if="validations[index]?.message" class="rate-error" severity="error" :data-testid="`model-rates-row-error-${index}`">{{ validations[index]?.message }}</VMessage>
      </div>
      <VMessage v-if="failure" severity="error" data-testid="model-rates-error">{{ failure }}</VMessage>
      <div class="actions">
        <VButton :label="t('access.settings.rateAdd')" size="small" severity="secondary" text :disabled="!loaded || busy" data-testid="model-rates-add" @click="add">
          <template #icon><Plus :size="14" /></template>
        </VButton>
        <VButton :label="saved ? t('access.rates.saved') : t('access.settings.save')" size="small" severity="secondary" :loading="busy" :disabled="!loaded || busy || hasErrors" data-testid="model-rates-save" @click="save" />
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

.description {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.rate-row {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-1);
  min-width: 0;
}

.rate {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
}

.rate-error {
  overflow-wrap: anywhere;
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
