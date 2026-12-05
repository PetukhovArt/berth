<script setup lang="ts">
import { computed, shallowRef, watch } from 'vue';
import { VMessage, VSelectButton } from '../../../shared/ui/kit';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { describeError, hubUsage, type HubUsage, type UsageGroup } from '../../../entities/session';

const props = defineProps<{ hub: string }>();

const DAY_MS = 24 * 60 * 60 * 1000;
type Period = '7' | '30' | 'all';

const { t, formatNumber } = useI18n();
const group = shallowRef<UsageGroup>('account');
const period = shallowRef<Period>('30');
const usage = shallowRef<HubUsage | null>(null);
const failure = shallowRef<string | null>(null);
let generation = 0;

const groupOptions = computed(() => [
  { label: t('access.hubUsage.account'), value: 'account' },
  { label: t('access.hubUsage.rule'), value: 'rule' },
  { label: t('access.hubUsage.workspace'), value: 'workspace' },
  { label: t('access.hubUsage.member'), value: 'member' },
]);

const periodOptions = computed(() => [
  { label: t('access.hubUsage.days', { count: 7 }), value: '7' },
  { label: t('access.hubUsage.days', { count: 30 }), value: '30' },
  { label: t('access.hubUsage.all'), value: 'all' },
]);

const GROUPS: readonly UsageGroup[] = ['account', 'rule', 'workspace', 'member'];
const pickGroup = (value: unknown) => {
  const next = GROUPS.find((item) => item === value);
  if (next) group.value = next;
};
const pickPeriod = (value: unknown) => {
  if (value === '7' || value === '30' || value === 'all') period.value = value;
};

async function load() {
  const mine = ++generation;
  const fromMs = period.value === 'all' ? null : Date.now() - Number(period.value) * DAY_MS;
  try {
    const next = await hubUsage(props.hub, group.value, fromMs);
    if (mine !== generation) return;
    usage.value = next;
    failure.value = null;
  } catch (error) {
    if (mine === generation) failure.value = describeError(error);
  }
}

watch([group, period, () => props.hub], () => void load(), { immediate: true });

const compact = (count: number) => formatNumber(count, { notation: 'compact' });
const money = (value: number | null) => (value === null ? t('access.hubUsage.noRate') : formatNumber(value, { style: 'currency', currency: 'USD' }));
const columnTitle = computed(() => groupOptions.value.find((option) => option.value === group.value)?.label ?? '');
</script>

<template>
  <div class="usage" :data-testid="`model-access-usage-${hub}`">
    <h4 class="head">{{ usage?.mine ? t('access.hubUsage.mine') : t('access.hubUsage.title') }}</h4>
    <div class="controls">
      <VSelectButton v-if="!usage?.mine" :model-value="group" :options="groupOptions" :label="t('access.hubUsage.groupBy')" @update:model-value="pickGroup" />
      <VSelectButton :model-value="period" :options="periodOptions" :label="t('access.hubUsage.period')" @update:model-value="pickPeriod" />
    </div>
    <VMessage v-if="failure" severity="error" size="small">{{ failure }}</VMessage>
    <p v-else-if="usage && !usage.rows.length" class="muted" data-testid="model-access-usage-empty">{{ t('access.hubUsage.empty') }}</p>
    <table v-else-if="usage" class="table">
      <thead>
        <tr>
          <th scope="col">{{ columnTitle }}</th>
          <th scope="col" class="num">{{ t('access.settings.rateInput') }}</th>
          <th scope="col" class="num">{{ t('access.settings.rateOutput') }}</th>
          <th scope="col" class="num">{{ t('access.usage.cost') }}</th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="row in usage.rows" :key="row.key">
          <th scope="row" class="name">{{ row.name }}</th>
          <td class="num" :data-label="t('access.settings.rateInput')">{{ compact(row.input) }}</td>
          <td class="num" :data-label="t('access.settings.rateOutput')">{{ compact(row.output) }}</td>
          <td class="num" :class="{ muted: row.cost === null }" :data-label="t('access.usage.cost')">{{ money(row.cost) }}</td>
        </tr>
      </tbody>
    </table>
    <p class="muted">{{ t('access.hubUsage.note') }}</p>
  </div>
</template>

<style scoped>
.usage {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
  min-width: 0;
}

.head {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  font-weight: 600;
  color: var(--vr-color-text-muted);
}

.controls {
  display: flex;
  flex-wrap: wrap;
  gap: var(--vr-space-2);
}

.table {
  width: 100%;
  border-collapse: collapse;
  font-size: var(--vr-font-size-sm);
}

.table th,
.table td {
  padding: var(--vr-space-1) var(--vr-space-2);
  border-top: 1px solid var(--vr-color-border);
  text-align: left;
  font-weight: 400;
}

.table thead th {
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
  border-top: none;
}

.name {
  overflow-wrap: anywhere;
}

.num {
  text-align: right;
  white-space: nowrap;
  font-variant-numeric: tabular-nums;
}

.table .num {
  text-align: right;
}

.muted {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

:root[data-vr-viewport='phone'] .table thead {
  display: none;
}

:root[data-vr-viewport='phone'] .table tr {
  display: flex;
  flex-wrap: wrap;
  gap: var(--vr-space-1) var(--vr-space-3);
  padding: var(--vr-space-2) 0;
  border-top: 1px solid var(--vr-color-border);
}

:root[data-vr-viewport='phone'] .table th,
:root[data-vr-viewport='phone'] .table td {
  padding: 0;
  border-top: none;
}

:root[data-vr-viewport='phone'] .table .name {
  flex-basis: 100%;
  font-weight: 600;
}

:root[data-vr-viewport='phone'] .table td::before {
  content: attr(data-label) ' ';
  color: var(--vr-color-text-muted);
}
</style>
