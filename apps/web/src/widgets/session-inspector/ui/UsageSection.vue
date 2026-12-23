<script setup lang="ts">
import { computed, shallowRef, watch } from 'vue';
import { VButton, VProgressBar, VTag } from '../../../shared/ui/kit';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { useScope, visibleInterval } from '../../../shared/lib/scope';
import { openSettings } from '../../../shared/model/nav';
import { AGENT_KIND_LABEL, agentUsage, getMetrics, isFiveHourWindow, isMonthWindow, PERSONAL_ACCESS, sessionKey, useUsageLimits, type AgentKind, type AgentUsage, type UsageWindow } from '../../../entities/session';
import InspectorSection from './InspectorSection.vue';

const REFRESH_MS = 15_000;
const WEEK_MINUTES = 10080;

const props = defineProps<{ panelKey: string; kind: AgentKind }>();

const { t, formatDate, formatNumber } = useI18n();
const usage = useUsageLimits();
const scope = useScope();
const tokens = shallowRef<number | null>(null);
const kept = shallowRef<AgentUsage | null>(null);

function windowLabel(window: UsageWindow): string {
  if (isFiveHourWindow(window)) return t('agents.metrics.windowFive');
  if (window.window_minutes === WEEK_MINUTES) return t('agents.metrics.windowWeek');
  if (isMonthWindow(window)) return t('agents.metrics.windowMonth');
  return t('agents.metrics.windowOther', { hours: Math.round(window.window_minutes / 60) });
}

const windows = computed(() =>
  usage.windows.value
    .filter((window) => window.kind === props.kind)
    .map((window) => {
      const percent = Math.min(100, Math.max(0, Math.round(window.used_percent)));
      const time = formatDate(window.resets_at_ms, { weekday: isFiveHourWindow(window) ? undefined : 'short', hour: '2-digit', minute: '2-digit' });
      return { key: `${window.kind}:${window.window_minutes}`, label: windowLabel(window), percent, meta: t('inspector.usage.resets', { percent, time }) };
    }),
);

const compact = (count: number) => formatNumber(count, { notation: 'compact' });
const teamPaid = computed(() => !!kept.value && kept.value.paidBy !== PERSONAL_ACCESS);
const paidBy = computed(() => (teamPaid.value ? (kept.value?.paidBy ?? '') : t('access.paidBy.personal')));
const cost = computed(() => {
  const value = kept.value?.cost ?? null;
  return value === null ? null : formatNumber(value, { style: 'currency', currency: 'USD' });
});

async function refreshTokens() {
  const key = props.panelKey;
  try {
    const [snapshot, rows] = await scope.load(Promise.all([getMetrics(), agentUsage().catch(() => [])]));
    if (key !== props.panelKey) return;
    const own = snapshot.sessions.find((metrics) => sessionKey(metrics.session) === key);
    tokens.value = own?.tokens ? own.tokens.by_model.reduce((sum, model) => sum + model.input + model.output + model.cache_read + model.cache_write_5m + model.cache_write_1h, 0) : null;
    kept.value = rows.find((row) => sessionKey({ Agent: row.agent }) === key && row.byModel.length) ?? null;
  } catch {
    if (key === props.panelKey) tokens.value = null;
  }
}

watch(
  () => props.panelKey,
  () => {
    tokens.value = null;
    kept.value = null;
    void refreshTokens();
  },
  { immediate: true },
);
visibleInterval(scope, REFRESH_MS, () => void refreshTokens());
</script>

<template>
  <InspectorSection :title="t('inspector.usage.title')" :meta="AGENT_KIND_LABEL[kind]" testid="inspector-usage">
    <template v-if="kept">
      <div class="row" data-testid="inspector-usage-paid-by">
        <span class="grow">{{ t('access.paidBy.label') }}</span>
        <span class="end" :class="{ mono: teamPaid }">{{ paidBy }}</span>
      </div>
      <VTag v-if="teamPaid" class="reported" :value="t('access.usage.reported')" severity="secondary" rounded />
      <div v-for="model in kept.byModel" :key="model.model" class="row" data-testid="inspector-usage-model">
        <span class="grow mono">{{ model.model }}</span>
        <span class="end">{{ t('access.usage.inOut', { input: compact(model.input + model.cache), output: compact(model.output) }) }}</span>
      </div>
      <div v-if="cost" class="row" data-testid="inspector-usage-cost">
        <span class="grow">{{ t('access.usage.cost') }}</span>
        <span class="end strong">{{ cost }}</span>
      </div>
      <p v-else class="note" data-testid="inspector-usage-no-rates">
        {{ t('access.usage.noRates') }}
        <VButton v-if="!teamPaid" link size="small" :label="t('access.usage.addRates')" @click="openSettings('sessions', 'rates')" />
      </p>
    </template>
    <div v-else-if="tokens !== null" class="row" data-testid="inspector-usage-tokens">
      <span class="grow">{{ t('inspector.usage.session') }}</span>
      <span class="end">{{ t('inspector.usage.tokens', { tokens: compact(tokens) }) }}</span>
    </div>
    <div v-for="window in windows" :key="window.key" class="window" data-testid="inspector-usage-window">
      <div class="row">
        <span class="grow">{{ window.label }}</span>
        <span class="end">{{ window.meta }}</span>
      </div>
      <VProgressBar class="bar" :value="window.percent" :label="window.label" :severity="window.percent >= 100 ? 'warn' : undefined" />
    </div>
    <p v-if="!kept && tokens === null && !windows.length" class="note">{{ t('inspector.usage.none') }}</p>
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

.reported {
  align-self: flex-start;
}
</style>
