<script setup lang="ts">
import { computed, shallowRef, watch } from 'vue';
import { VButton, VProgressBar } from '../../../shared/ui/kit';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { useScope, visibleInterval } from '../../../shared/lib/scope';
import { openSettings } from '../../../shared/model/nav';
import { AGENT_KIND_LABEL, agentUsage, getMetrics, isFiveHourWindow, isMonthWindow, PERSONAL_ACCESS, sessionKey, useUsageLimits, type AgentKind, type AgentUsage, type UsageWindow } from '../../../entities/session';
import InspectorSection from './InspectorSection.vue';

const REFRESH_MS = 15_000;
const MAX_SAMPLE_AGE_MS = REFRESH_MS * 2;
const WEEK_MINUTES = 10080;

const props = defineProps<{ panelKey: string; kind: AgentKind }>();

const { t, formatDate, formatNumber } = useI18n();
const usage = useUsageLimits();
const scope = useScope();
const state = shallowRef<'loading' | 'ready' | 'error'>('loading');
const tokens = shallowRef<number | null>(null);
const kept = shallowRef<AgentUsage | null>(null);
let request = 0;

function windowLabel(window: UsageWindow): string {
  if (isFiveHourWindow(window)) return t('agents.metrics.windowFive');
  if (window.window_minutes === WEEK_MINUTES) return t('agents.metrics.windowWeek');
  if (isMonthWindow(window)) return t('agents.metrics.windowMonth');
  return t('agents.metrics.windowOther', { hours: Math.round(window.window_minutes / 60) });
}

const windows = computed(() =>
  usage.windows.value
    .filter((window) => window.kind === props.kind && Number.isFinite(window.used_percent) && window.resets_at_ms > Date.now())
    .map((window) => {
      const percent = Math.min(100, Math.max(0, Math.round(window.used_percent)));
      const time = formatDate(window.resets_at_ms, { weekday: isFiveHourWindow(window) ? undefined : 'short', hour: '2-digit', minute: '2-digit' });
      return { key: `${window.kind}:${window.window_minutes}`, label: windowLabel(window), percent, meta: t('inspector.usage.resets', { percent, time }) };
    }),
);

const compact = (count: number) => formatNumber(count, { notation: 'compact' });
const teamPaid = computed(() => !!kept.value?.paidBy && kept.value.paidBy !== PERSONAL_ACCESS);
const paidBy = computed(() => (teamPaid.value ? (kept.value?.paidBy ?? '') : t('access.paidBy.personal')));
const cost = computed(() => {
  const value = kept.value?.cost ?? null;
  return value === null ? null : formatNumber(value, { style: 'currency', currency: 'USD' });
});

function partialTotal(row: AgentUsage): number | null {
  if (!row.partial || !row.totalKnown || !row.byModel.length) return null;
  return row.byModel.reduce((sum, model) => sum + model.input + model.cache + model.output, 0);
}

async function liveTotal(key: string): Promise<number | null> {
  const snapshot = await getMetrics();
  if (!snapshot.sampled_at_ms) return null;
  const own = snapshot.sessions.find((metrics) => sessionKey(metrics.session) === key);
  if (!own?.tokens?.by_model.length) return null;
  if (Date.now() - snapshot.sampled_at_ms > MAX_SAMPLE_AGE_MS) throw new Error(t('access.usage.unavailable'));
  let count = 0;
  for (const model of own.tokens.by_model) {
    const buckets = [model.input, model.output, model.cache_read, model.cache_write_5m, model.cache_write_1h];
    if (!buckets.every((n) => Number.isSafeInteger(n) && n >= 0)) return null;
    count += buckets.reduce((sum, n) => sum + n, 0);
  }
  return Number.isSafeInteger(count) ? count : null;
}

async function refreshTokens() {
  const key = props.panelKey;
  const current = ++request;
  try {
    const rows = await scope.load(agentUsage());
    if (current !== request) return;
    const row = rows.find((item) => sessionKey({ Agent: item.agent }) === key);
    const total = row ? partialTotal(row) : await scope.load(liveTotal(key));
    if (current !== request) return;
    kept.value = row ?? null;
    tokens.value = total;
    state.value = 'ready';
  } catch {
    if (current !== request) return;
    kept.value = null;
    tokens.value = null;
    state.value = 'error';
  }
}

watch(
  () => props.panelKey,
  () => {
    tokens.value = null;
    kept.value = null;
    state.value = 'loading';
    void refreshTokens();
  },
  { immediate: true },
);
visibleInterval(scope, REFRESH_MS, () => void refreshTokens());
</script>

<template>
  <InspectorSection class="usage" :title="t('inspector.usage.title')" :meta="AGENT_KIND_LABEL[kind]" testid="inspector-usage">
    <p v-if="state === 'loading'" class="note" role="status">{{ t('access.usage.loading') }}</p>
    <p v-else-if="state === 'error'" class="note" role="status">{{ t('access.usage.unavailable') }}</p>
    <template v-else-if="kept">
      <div v-if="kept.paidBy" class="row" data-testid="inspector-usage-paid-by">
        <span class="grow">{{ t('access.paidBy.label') }}</span>
        <span class="end" :class="{ mono: teamPaid }">{{ paidBy }}</span>
      </div>
      <p v-if="!kept.byModel.length || kept.totalKnown === false" class="note" data-testid="inspector-usage-incomplete">
        {{ t('access.usage.incomplete') }}
      </p>
      <template v-else>
        <div v-for="model in kept.byModel" :key="model.model" class="row" data-testid="inspector-usage-model">
          <span class="grow" :class="{ mono: model.model !== 'unknown' }">{{ model.model === 'unknown' ? t('access.usage.unknown') : model.model }}</span>
          <span class="end">{{ t('access.usage.inOut', { input: compact(model.input + model.cache), output: compact(model.output) }) }}</span>
        </div>
        <p v-if="kept.partial === null || kept.totalKnown === null" class="note">{{ t('access.usage.unverified') }}</p>
        <p v-if="kept.partial && kept.totalKnown" class="note" data-testid="inspector-usage-partial">{{ t('access.usage.partial') }}</p>
        <div v-else-if="cost" class="row" data-testid="inspector-usage-cost">
          <span class="grow">{{ t('access.usage.estimate') }}</span>
          <span class="end strong">{{ cost }}</span>
        </div>
        <template v-else-if="kept.missingRates">
          <p class="note" data-testid="inspector-usage-no-rates">{{ t('access.usage.noRates') }}</p>
          <VButton class="rates" outlined :label="t('access.usage.addRates')" @click="openSettings('sessions', 'rates')" />
        </template>
        <p v-else class="note">{{ t('access.usage.noEstimate') }}</p>
      </template>
    </template>
    <p v-else-if="tokens === null && !windows.length" class="note">{{ t('inspector.usage.none') }}</p>
    <div v-if="tokens !== null" class="row" data-testid="inspector-usage-tokens">
      <span class="grow">{{ t('inspector.usage.session') }}</span>
      <span class="end">{{ t('inspector.usage.tokens', { tokens: compact(tokens) }) }}</span>
    </div>
    <h4 v-if="windows.length" class="note">{{ t('access.usage.quota') }}</h4>
    <div v-for="window in windows" :key="window.key" class="window" data-testid="inspector-usage-window">
      <div class="row">
        <span class="grow">{{ window.label }}</span>
        <span class="end">{{ window.meta }}</span>
      </div>
      <VProgressBar class="bar" :value="window.percent" :label="window.label" :severity="window.percent >= 100 ? 'warn' : undefined" />
    </div>
  </InspectorSection>
</template>

<style scoped>
.window {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.bar {
  height: 4px;
}

.mono {
  font-family: var(--vr-font-mono);
}

.strong {
  font-weight: 600;
}

.usage .row {
  flex-wrap: wrap;
}

.usage .row > .grow {
  flex-basis: auto;
}

.usage .row > .grow,
.usage .row > .end {
  max-width: 100%;
  white-space: normal;
  overflow-wrap: anywhere;
  color: var(--vr-color-text);
}

.usage .note {
  color: var(--vr-color-text-muted);
}

.rates {
  align-self: flex-start;
}
</style>
