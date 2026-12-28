<script setup lang="ts">
import { computed, shallowRef } from 'vue';
import FactoryDeliveries from './FactoryDeliveries.vue';
import { VSelectButton } from '../../../shared/ui/kit';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { analyze, mergeObservable, type Gap, type HubDeliveries, type Period, type Ratio } from '../model/analytics';
import { hubLabel } from '../model/factory';
import { formatDuration, gapText, perMergeText, ratioText, shareText } from '../model/delivery-text';

const props = defineProps<{ hubs: HubDeliveries[]; now: number }>();

const PERIODS: readonly Period[] = [7, 30, 90, 'all'];

const { t, formatNumber } = useI18n();
const period = shallowRef<Period>(30);

const periodOptions = computed(() => PERIODS.map((value) => ({ value: String(value), label: value === 'all' ? t('factory.results.all') : t('factory.results.days', { count: value }), testId: `factory-period-${value}` })));
const pickPeriod = (value: unknown) => {
  const next = PERIODS.find((item) => String(item) === value);
  if (next) period.value = next;
};

const reporting = computed(() => props.hubs.filter((hub) => hub.deliveries !== null));
const silent = computed(() => props.hubs.filter((hub) => hub.deliveries === null));
const mergeless = computed(() => props.hubs.filter((hub) => hub.deliveries?.length && !hub.deliveries.some(mergeObservable)));
const truncated = computed(() => props.hubs.filter((hub) => hub.truncated));
const result = computed(() => analyze(props.hubs, period.value, props.now));
const current = computed(() => result.value.current);

const leftOut = (known: number) => (current.value.merged > known ? t('factory.results.leftOut', { count: current.value.merged - known }) : null);

const span = computed(() => (period.value === 'all' ? null : t('factory.results.days', { count: period.value })));
const noComparison = computed(() => {
  if (span.value === null) return null;
  if (result.value.previousIncomplete) return t('factory.results.previousIncomplete', { span: span.value });
  return result.value.previous?.deliveries.length ? null : t('factory.results.previousNone', { span: span.value });
});
const before = (text: string | null) => {
  if (span.value === null || noComparison.value) return null;
  return text === null ? t('factory.results.previousNone', { span: span.value }) : t('factory.results.previous', { span: span.value, value: text });
};
const observed = computed(() => reporting.value.length > mergeless.value.length);
const noMerged = computed(() => t(observed.value && !result.value.incomplete ? 'factory.results.noMerged' : 'factory.results.unknown'));
const partial = computed(() => (result.value.incomplete ? t('factory.results.partial') : null));

const namedGaps = (gaps: Gap[]) => gaps.map(({ code, count }) => ({ code, text: gapText(code), count: formatNumber(count) }));

type Shown = { ratio: Ratio | null; gaps: Gap[] };

const evidence = (ratio: Ratio | null, merged: number) => (ratio?.exact ? null : t('factory.results.fullEvidence', { count: formatNumber(ratio?.known ?? 0), total: formatNumber(merged) }));

function figure<T extends Shown>(pick: (summary: typeof current.value) => T, format: typeof shareText, counts: (value: T, merged: number) => string) {
  const now = pick(current.value);
  const previous = result.value.previous;
  const then = previous ? pick(previous) : null;
  const thenRatio = then?.ratio ?? null;
  const past = previous && then && thenRatio ? [counts(then, previous.merged), evidence(thenRatio, previous.merged)].filter((part) => part !== null).join(', ') : null;
  return {
    value: now.ratio && ratioText(now.ratio, thenRatio, format),
    exact: !!now.ratio?.exact && !partial.value,
    basis: now.ratio && counts(now, current.value.merged),
    evidence: evidence(now.ratio, current.value.merged),
    gaps: namedGaps(now.gaps),
    before: now.ratio ? before(thenRatio && `${ratioText(thenRatio, now.ratio, format)} (${past})`) : null,
  };
}

const interventions = computed(() =>
  figure(
    (summary) => summary.interventions,
    perMergeText,
    ({ recorded }, merged) => t('factory.results.across', { count: t('factory.results.interventionCount', { count: recorded }), total: t('factory.results.inMerged', { count: merged }) }),
  ),
);

const firstPass = computed(() =>
  figure(
    (summary) => summary.firstPass,
    shareText,
    ({ accepted }, merged) => t('factory.results.of', { count: formatNumber(accepted), total: t('factory.results.ofMerged', { count: merged }) }),
  ),
);

const secondary = computed(() => {
  const now = current.value;
  const then = result.value.previous;
  const returned = ({ returned: count, known }: { returned: number; known: number }) => t('factory.results.of', { count: formatNumber(count), total: t('factory.results.ofMerged', { count: known }) });
  return [
    {
      id: 'lead',
      label: t('factory.results.lead'),
      value: now.lead === null ? noMerged.value : formatDuration(now.lead),
      note: now.lead === null ? null : partial.value,
      before: now.lead === null ? null : before(then?.lead == null ? null : formatDuration(then.lead)),
    },
    {
      id: 'rework',
      label: t('factory.results.rework'),
      value: !now.merged ? noMerged.value : now.rework.known ? returned(now.rework) : t('factory.results.unknown'),
      note: [leftOut(now.rework.known), now.rework.known ? partial.value : null].filter(Boolean).join(', '),
      before: now.rework.known ? before(then?.rework.known ? returned(then.rework) : null) : null,
    },
    {
      id: 'unmerged',
      label: t('factory.results.unmerged'),
      value: observed.value ? formatNumber(now.unmerged) : t('factory.results.unknown'),
      note: observed.value ? partial.value : null,
      before: observed.value && then ? before(formatNumber(then.unmerged)) : null,
    },
  ];
});
</script>

<template>
  <section class="results" :aria-label="t('factory.results.title')" data-testid="factory-results">
    <VSelectButton v-if="reporting.length" class="period" :model-value="String(period)" :options="periodOptions" :label="t('factory.results.period')" data-testid="factory-period" @update:model-value="pickPeriod" />
    <p v-for="hub in silent" :key="hub.hub" class="note" data-testid="factory-not-reported">{{ t('factory.results.notReported', { hub: hubLabel(hub.hub) }) }}</p>
    <p v-for="hub in mergeless" :key="hub.hub" class="note" data-testid="factory-mergeless">{{ t('factory.results.mergeless', { hub: hubLabel(hub.hub) }) }}</p>
    <template v-if="result.incomplete">
      <p v-for="hub in truncated" :key="hub.hub" class="note" data-testid="factory-truncated">{{ t('factory.results.truncated', { hub: hubLabel(hub.hub), count: hub.deliveries?.length ?? 0 }) }}</p>
    </template>
    <template v-if="reporting.length">
      <p v-if="!current.deliveries.length" class="note" data-testid="factory-period-empty">{{ t('factory.results.nothing') }}</p>
      <div v-else class="figures" aria-live="polite">
        <div class="figure" data-testid="factory-interventions">
          <h3 class="label">{{ t('factory.results.interventions') }}</h3>
          <p v-if="!current.merged" class="value word">{{ noMerged }}</p>
          <template v-else>
            <p class="value" :class="{ word: interventions.value === null, bound: !interventions.exact }">{{ interventions.value ?? t('factory.results.unknown') }}</p>
            <p v-if="interventions.value !== null && partial" class="note evidence" data-testid="factory-partial">{{ partial }}</p>
            <p v-if="interventions.basis" class="basis">{{ interventions.basis }}</p>
            <p v-if="interventions.evidence" class="note evidence" data-testid="factory-evidence">{{ interventions.evidence }}</p>
            <ul v-if="interventions.gaps.length" class="gaps" data-testid="factory-gaps">
              <li v-for="gap in interventions.gaps" :key="gap.code ?? ''" class="note">{{ gap.text }}: {{ gap.count }}</li>
            </ul>
            <p v-if="interventions.before" class="note" data-testid="factory-before">{{ interventions.before }}</p>
          </template>
        </div>
        <div class="figure" data-testid="factory-first-pass">
          <h3 class="label">{{ t('factory.results.firstPass') }}</h3>
          <p v-if="!current.merged" class="value word">{{ noMerged }}</p>
          <template v-else>
            <p class="value" :class="{ word: firstPass.value === null, bound: !firstPass.exact }">{{ firstPass.value ?? t('factory.results.unknown') }}</p>
            <p v-if="firstPass.value !== null && partial" class="note evidence" data-testid="factory-partial">{{ partial }}</p>
            <p v-if="firstPass.basis" class="basis">{{ firstPass.basis }}</p>
            <p v-if="firstPass.evidence" class="note evidence" data-testid="factory-evidence">{{ firstPass.evidence }}</p>
            <ul v-if="firstPass.gaps.length" class="gaps" data-testid="factory-gaps">
              <li v-for="gap in firstPass.gaps" :key="gap.code ?? ''" class="note">{{ gap.text }}: {{ gap.count }}</li>
            </ul>
            <p v-if="firstPass.before" class="note" data-testid="factory-before">{{ firstPass.before }}</p>
          </template>
        </div>
      </div>
      <dl v-if="current.deliveries.length" class="secondary">
        <div v-for="row in secondary" :key="row.id" class="row" :data-testid="`factory-${row.id}`">
          <dt>{{ row.label }}</dt>
          <dd>
            {{ row.value }}
            <span v-if="row.note" class="note">{{ row.note }}</span>
            <span v-if="row.before" class="note">{{ row.before }}</span>
          </dd>
        </div>
      </dl>
      <p v-if="current.deliveries.length && noComparison" class="note" data-testid="factory-no-comparison">{{ noComparison }}</p>
      <FactoryDeliveries v-if="current.deliveries.length" :key="period" :deliveries="current.deliveries" :many-hubs="hubs.length > 1" />
    </template>
  </section>
</template>

<style scoped>
.results {
  container: factory-results / inline-size;
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: var(--vr-space-3);
  margin-bottom: var(--vr-space-6);
}

.results > * {
  max-width: 100%;
}

.figures {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(18rem, 100%), 1fr));
  gap: var(--vr-space-5) var(--vr-space-8);
  align-self: stretch;
}

.label {
  margin: 0;
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
}

.value {
  margin: 0;
  font-size: calc(var(--vr-font-size-display) * 1.4);
  font-weight: 600;
  line-height: 1.25;
  font-variant-numeric: tabular-nums;
}

.value::first-letter,
.evidence::first-letter {
  text-transform: uppercase;
}

.bound {
  font-size: var(--vr-font-size-display);
  line-height: 1.75;
}

.word {
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xl);
  line-height: 1.6;
}

.basis {
  margin: 0;
  font-size: var(--vr-font-size-sm);
}

.note {
  margin: 0;
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
  line-height: 1.5;
  overflow-wrap: anywhere;
}

.gaps {
  margin: 0;
  padding: 0 0 0 var(--vr-space-4);
}

.secondary {
  display: grid;
  align-self: stretch;
  gap: var(--vr-space-2);
  margin: 0;
  font-size: var(--vr-font-size-label);
}

.row {
  display: grid;
  grid-template-columns: minmax(0, 11rem) minmax(0, 1fr);
  gap: var(--vr-space-3);
}

.row dt {
  color: var(--vr-color-text-muted);
}

.row dd {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  gap: 0 var(--vr-space-3);
  margin: 0;
}

@container factory-results (max-width: 30rem) {
  .period {
    --vr-segmented-pad: var(--vr-space-1);
  }

  .row {
    grid-template-columns: minmax(0, 1fr);
    gap: 0;
  }
}
</style>
