<script setup lang="ts">
import { computed, shallowRef } from 'vue';
import { ChevronRight, MessageSquare } from '../../../shared/ui/icons';
import { VButton, VRowButton } from '../../../shared/ui/kit';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { mergeObservable, type HubDelivery } from '../model/analytics';
import { formatDuration, gapText, reasonsOf } from '../model/delivery-text';
import { hubLabel } from '../model/factory';
import { openItemChannel } from '../model/item-channel';

const props = defineProps<{ deliveries: HubDelivery[]; manyHubs: boolean }>();

const FIRST = 5;
const STEP = 10;

const { t, formatDate, formatNumber } = useI18n();
const limit = shallowRef(FIRST);
const openId = shallowRef<string | null>(null);

const shown = computed(() => props.deliveries.slice(0, limit.value));
const rest = computed(() => props.deliveries.length - shown.value.length);

function mergeText(delivery: HubDelivery): string {
  if (delivery.merged_at !== null) return t('factory.results.merged', { date: formatDate(delivery.merged_at, { dateStyle: 'medium' }) });
  return t(mergeObservable(delivery) ? 'factory.results.notMerged' : 'factory.results.mergeUnseen', { state: delivery.state });
}

function interventionsText(delivery: HubDelivery): string {
  if (delivery.interventions !== null) return formatNumber(delivery.interventions);
  const reason = gapText(delivery.interventions_gap ?? null);
  return delivery.recorded_interventions ? t('factory.results.interventionsGap', { count: delivery.recorded_interventions, reason }) : t('factory.results.notCounted', { reason });
}

function firstPassText(delivery: HubDelivery): string {
  if (delivery.first_pass === null) return t('factory.results.notCounted', { reason: gapText(delivery.first_pass_gap) });
  return t(delivery.first_pass ? 'factory.results.yes' : 'factory.results.no');
}

function modeText(mode: string | null): string {
  if (mode === 'single') return t('factory.results.single');
  if (mode === 'per_stage') return t('factory.results.perStage');
  return mode ?? t('factory.results.unknown');
}

function facts(delivery: HubDelivery): { id: string; label: string; value: string }[] {
  const unknown = t('factory.results.unknown');
  return [
    ...(props.manyHubs ? [{ id: 'hub', label: t('factory.results.hub'), value: hubLabel(delivery.hub) }] : []),
    { id: 'interventions', label: t('factory.results.interventionsLabel'), value: interventionsText(delivery) },
    { id: 'answers', label: t('factory.results.answers'), value: delivery.owner_answers === null ? unknown : formatNumber(delivery.owner_answers) },
    { id: 'retries', label: t('factory.results.retries'), value: formatNumber(delivery.automatic_retries) },
    ...(delivery.merged_at === null ? [] : [{ id: 'first-pass', label: t('factory.results.firstPass'), value: firstPassText(delivery) }]),
    { id: 'rework', label: t('factory.results.reworkMoves'), value: delivery.rework === null ? unknown : formatNumber(delivery.rework) },
    {
      id: 'failed',
      label: t('factory.results.failedStages'),
      value: delivery.failed_stages.map(({ stage, role, count }) => t('factory.results.failedStage', { count, name: stage === null ? role : `${stage} (${role})` })).join(', ') || t('factory.results.none'),
    },
    ...(delivery.merged_at === null ? [] : [{ id: 'lead', label: t('factory.results.leadOne'), value: formatDuration(delivery.merged_at - delivery.started_at) }]),
    { id: 'started', label: t('factory.results.started'), value: formatDate(delivery.started_at) },
    { id: 'profile', label: t('factory.results.profile'), value: delivery.profile ?? unknown },
    { id: 'mode', label: t('factory.results.mode'), value: modeText(delivery.mode) },
    { id: 'tokens', label: t('factory.results.tokens'), value: delivery.tokens === null ? t('factory.results.tokensUnknown') : formatNumber(delivery.tokens) },
  ];
}
</script>

<template>
  <section class="deliveries" data-testid="factory-deliveries">
    <h3 class="heading">{{ t('factory.results.list') }}</h3>
    <ul v-auto-animate class="rows">
      <li v-for="(delivery, index) in shown" :key="delivery.id">
        <VRowButton :aria-expanded="openId === delivery.id" :aria-controls="`factory-delivery-${index}`" :data-key="delivery.key" :data-hub="delivery.hub" data-testid="factory-delivery" @click="openId = openId === delivery.id ? null : delivery.id">
          <template #leading><ChevronRight :size="14" class="chevron" aria-hidden="true" /></template>
          <span class="line">
            <span class="key">{{ delivery.key }}</span>
            <span v-if="manyHubs" class="muted">{{ hubLabel(delivery.hub) }}</span>
            <span class="muted">{{ mergeText(delivery) }}</span>
          </span>
          <span v-if="reasonsOf(delivery)" class="line why">{{ reasonsOf(delivery) }}</span>
        </VRowButton>
        <div v-if="openId === delivery.id" :id="`factory-delivery-${index}`" class="detail" data-testid="factory-delivery-detail">
          <dl class="facts">
            <div v-for="fact in facts(delivery)" :key="fact.id" class="fact" :data-fact="fact.id">
              <dt>{{ fact.label }}</dt>
              <dd>{{ fact.value }}</dd>
            </div>
          </dl>
          <VButton size="small" severity="secondary" :label="t('factory.group.openChannel')" data-testid="factory-delivery-channel" @click="openItemChannel(delivery)">
            <template #icon><MessageSquare :size="14" /></template>
          </VButton>
        </div>
      </li>
    </ul>
    <VButton v-if="rest > 0" size="small" severity="secondary" text :label="t('factory.results.more', { count: Math.min(STEP, rest) })" data-testid="factory-deliveries-more" @click="limit += STEP" />
  </section>
</template>

<style scoped>
.deliveries {
  align-self: stretch;
}

.heading {
  margin: 0 0 var(--vr-space-1);
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
}

.rows {
  margin: 0 calc(-1 * var(--vr-space-2));
  padding: 0;
  list-style: none;
}

.chevron {
  color: var(--vr-color-text-muted);
  transition: transform var(--vr-motion-fast) var(--vr-motion-ease-standard);
}

[aria-expanded='true'] .chevron {
  transform: rotate(90deg);
}

.line {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  gap: 0 var(--vr-space-3);
  white-space: normal;
}

.key {
  min-width: 0;
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-xs);
  overflow-wrap: anywhere;
}

.why {
  line-height: 1.5;
}

.muted {
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
  font-variant-numeric: tabular-nums;
}

.detail {
  padding: var(--vr-space-1) var(--vr-space-2) var(--vr-space-4) calc(var(--vr-space-2) + 21px);
}

.facts {
  display: grid;
  gap: var(--vr-space-1);
  margin: 0 0 var(--vr-space-3);
  font-size: var(--vr-font-size-label);
}

.fact {
  display: grid;
  grid-template-columns: minmax(0, 11rem) minmax(0, 1fr);
  gap: var(--vr-space-3);
}

.fact dt {
  color: var(--vr-color-text-muted);
}

.fact dd {
  margin: 0;
  overflow-wrap: anywhere;
}

@container factory-results (max-width: 30rem) {
  .fact {
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
  }
}
</style>
