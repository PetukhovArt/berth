<script setup lang="ts">
import { computed, ref } from 'vue';
import FactoryMonitor from './FactoryMonitor.vue';
import FactoryResults from './FactoryResults.vue';
import { openSettings } from '../../../shared/model/nav';
import type { DockviewPanelApi } from 'dockview-vue';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import Skeleton from '../../../shared/ui/Skeleton.vue';
import { CircleQuestionMark, RefreshCw } from '../../../shared/ui/icons';
import { VButton, VMessage, VRowButton, VTag, vTooltip } from '../../../shared/ui/kit';
import { hubLabel, useFactory, type FactoryItem, type Outlier } from '../model/factory';
import { itemChannelError, openItemChannel } from '../model/item-channel';

const props = defineProps<{ panel?: DockviewPanelApi }>();
const { t, formatDate, formatTime, formatNumber, formatRelative } = useI18n();
const { data, failure, loading, updatedAt, refresh } = useFactory(props.panel);
const monitor = ref(true);
const items = computed(() => data.value ? [...data.value.waiting, ...data.value.byState.flatMap(group => group.items)] : []);

const empty = computed(() => data.value !== null && !data.value.errors.length && !data.value.waiting.length && !data.value.byState.length && !data.value.hubs.some((hub) => hub.deliveries?.length));
const reported = computed(() => !data.value?.hubs.some((hub) => hub.deliveries === null));
const manyHubs = computed(() => (data.value?.hubs.length ?? 0) > 1);
const slowest = computed(() => Math.max(1, ...(data.value?.roles ?? []).map((role) => role.median_ms ?? 0)));

function minutes(ms: number | null): string {
  if (ms === null) return '–';
  return formatNumber(ms / 60_000, { style: 'unit', unit: 'minute', unitDisplay: 'short', maximumFractionDigits: ms < 60_000 ? 1 : 0 });
}

function tokenLabel(count: number | null): string {
  return count === null ? '–' : t('factory.tokens', { amount: formatNumber(count, { notation: 'compact', maximumFractionDigits: 1 }) });
}

function logShare(ms: number | null): string {
  if (!ms) return '0%';
  return `${Math.max(4, (Math.log10(1 + ms / 1000) / Math.log10(1 + slowest.value / 1000)) * 100)}%`;
}

function factor(outlier: Outlier): string {
  const value = outlier.time_over_median ?? outlier.tokens_over_median ?? 1;
  return value >= 1 ? `×${formatNumber(value, { maximumFractionDigits: 1 })}` : `÷${formatNumber(1 / value, { maximumFractionDigits: 1 })}`;
}

function why(item: FactoryItem): string {
  return item.card?.text.split('\n')[0] ?? item.waiting_for ?? '';
}
</script>

<template>
  <section class="factory" data-testid="factory-view">
    <div class="toolbar vr-toolbar">
      <span class="title">{{ t('factory.title') }}</span>
      <VButton size="small" severity="secondary" :outlined="!monitor" :label="t('factory.control.monitor')" data-testid="factory-show-monitor" @click="monitor = true" />
      <VButton size="small" severity="secondary" :outlined="monitor" :label="t('factory.control.dashboard')" data-testid="factory-show-dashboard" @click="monitor = false" />
      <span class="spacer" />
      <VButton severity="secondary" size="small" :label="t('factory.preview.settings')" data-testid="factory-settings" @click="openSettings('factory')" />
      <span v-if="updatedAt" class="muted vr-wide-only" data-testid="factory-updated">{{ t('factory.updated', { time: formatTime(updatedAt) }) }}</span>
      <VButton v-if="!monitor" severity="secondary" size="small" :label="t('factory.refresh')" :loading="loading" data-testid="factory-refresh" @click="refresh()">
        <template #icon><RefreshCw :size="14" /></template>
      </VButton>
    </div>
    <VMessage v-if="failure" severity="error" data-testid="factory-failed">{{ data && updatedAt ? t('factory.stale', { message: failure, time: formatDate(updatedAt) }) : t('factory.failed', { message: failure }) }}</VMessage>
    <VMessage v-for="error in data?.errors ?? []" :key="error.hub" severity="warn" data-testid="factory-hub-error">{{ t(error.refused ? 'factory.hubRefused' : 'factory.hubFailed', { hub: hubLabel(error.hub), message: error.message }) }}</VMessage>
    <VMessage v-if="itemChannelError" severity="error" data-testid="factory-channel-failed">{{ itemChannelError }}</VMessage>
    <FactoryMonitor v-if="monitor" :items="items" :live-error="!!failure || !!data?.errors.length" @refresh="refresh" />
    <div v-else class="body">
      <Skeleton v-if="!data && !failure" data-testid="factory-loading" />
      <p v-if="empty" class="muted pad" data-testid="factory-empty">{{ t('factory.empty') }}</p>
      <template v-if="data">
        <FactoryResults v-if="data.hubs.length && !(empty && reported)" :hubs="data.hubs" :now="updatedAt ?? 0" />
        <section v-if="data.waiting.length" class="group" data-testid="factory-waiting">
          <h3 class="heading">{{ t('factory.waiting') }} <span class="count">{{ data.waiting.length }}</span></h3>
          <ul class="rows">
            <li v-for="item in data.waiting" :key="`${item.hub}/${item.key}`">
              <VRowButton :data-key="item.key" data-testid="factory-item" @click="openItemChannel(item)">
                <template #leading><CircleQuestionMark :size="14" class="ask" /></template>
                <span class="key">{{ item.key }}</span>
                <span v-if="manyHubs" class="muted hub">{{ hubLabel(item.hub) }}</span>
                <span class="why vr-truncate">{{ why(item) }}</span>
                <template #trailing><span class="meta">
                  <VTag :value="item.state" severity="secondary" rounded />
                  <span class="muted">{{ formatRelative(item.updated_at, 'short') }}</span>
                </span></template>
              </VRowButton>
            </li>
          </ul>
        </section>
        <section v-for="group in data.byState" :key="group.state" class="group" :data-state="group.state" data-testid="factory-state">
          <h3 class="heading">{{ group.state }} <span class="count">{{ group.items.length }}</span></h3>
          <ul class="rows">
            <li v-for="item in group.items" :key="`${item.hub}/${item.key}`">
              <VRowButton :data-key="item.key" data-testid="factory-item" @click="openItemChannel(item)">
                <span class="key">{{ item.key }}</span>
                <span v-if="manyHubs" class="muted hub">{{ hubLabel(item.hub) }}</span>
                <span v-if="item.live_run" class="live">{{ t('factory.live') }}</span>
                <template #trailing><span class="meta">
                  <span v-if="item.owner_answers" v-tooltip="t('factory.answersTitle')" class="muted">{{ t('factory.answers', { count: item.owner_answers }) }}</span>
                  <span class="muted">{{ formatRelative(item.updated_at, 'short') }}</span>
                </span></template>
              </VRowButton>
            </li>
          </ul>
        </section>
        <section v-if="data.roles.length" class="group" data-testid="factory-roles">
          <h3 class="heading">{{ t('factory.roles') }}</h3>
          <div v-for="role in data.roles" :key="`${role.hub}/${role.role}`" class="role" :data-role="role.role">
            <span class="name vr-truncate">{{ role.role }} <span v-if="manyHubs" class="muted">{{ hubLabel(role.hub) }}</span></span>
            <span class="bar" aria-hidden="true"><span class="fill" :style="{ width: logShare(role.median_ms) }" /></span>
            <span class="muted">{{ minutes(role.median_ms) }}</span>
            <span class="muted">{{ tokenLabel(role.median_tokens) }}</span>
            <span class="muted">{{ t('factory.runs', { count: role.runs }) }}</span>
          </div>
          <p class="muted note">{{ t('factory.logScale') }}</p>
        </section>
        <section v-if="data.outliers.length" class="group" data-testid="factory-outliers">
          <h3 class="heading">{{ t('factory.outliers') }} <span class="count">{{ data.outliers.length }}</span></h3>
          <ul class="rows">
            <li v-for="outlier in data.outliers" :key="`${outlier.hub}/${outlier.run}-${outlier.at}`">
              <VRowButton v-tooltip="t('factory.openRun', { run: outlier.run })" :data-run="outlier.run" data-testid="factory-outlier" @click="openItemChannel(outlier)">
                <span class="key">{{ outlier.key }}</span>
                <span v-if="manyHubs" class="muted hub">{{ hubLabel(outlier.hub) }}</span>
                <span class="why vr-truncate">{{ outlier.stage ?? outlier.role }}</span>
                <template #trailing><span class="meta">
                  <span class="factor">{{ factor(outlier) }}</span>
                  <span class="muted">{{ minutes(outlier.duration_ms) }}</span>
                  <span class="muted">{{ tokenLabel(outlier.tokens) }}</span>
                </span></template>
              </VRowButton>
            </li>
          </ul>
        </section>
      </template>
    </div>
  </section>
</template>

<style scoped>
.factory {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
  background: var(--vr-color-canvas);
}

.toolbar {
  flex: none;
  flex-wrap: wrap;
  gap: 10px;
  min-height: 44px;
  padding: 0 12px 0 var(--vr-space-4);
  border-bottom: 1px solid var(--vr-color-border);
  background: var(--vr-color-surface);
}

.title {
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
}

.spacer {
  flex: 1;
}

.body {
  flex: 1;
  min-height: 0;
  overflow: auto;
  padding: var(--vr-space-3) var(--vr-space-4);
}

.group {
  margin-bottom: var(--vr-space-4);
}

.heading {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  margin: 0 0 var(--vr-space-1);
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
  font-weight: 600;
  text-transform: uppercase;
}

.count {
  color: var(--vr-color-text-subtle);
  font-weight: 400;
}

.rows {
  margin: 0;
  padding: 0;
  list-style: none;
}

.key {
  flex: none;
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-xs);
}

.why {
  margin-left: var(--vr-space-2);
  color: var(--vr-color-text-muted);
}

.ask {
  color: var(--vr-status-feedback);
}

.live {
  margin-left: var(--vr-space-2);
  color: var(--vr-status-running);
  font-size: var(--vr-font-size-xs);
}

.meta {
  display: inline-flex;
  align-items: center;
  gap: var(--vr-space-3);
}

.factor {
  color: var(--vr-status-feedback);
  font-variant-numeric: tabular-nums;
}

.hub {
  margin-left: var(--vr-space-2);
}

.muted {
  margin: 0;
  color: var(--vr-color-text-subtle);
  font-size: var(--vr-font-size-xs);
  font-variant-numeric: tabular-nums;
}

.pad {
  padding: var(--vr-space-2) 0;
}

.role {
  display: grid;
  grid-template-columns: minmax(80px, 240px) 1fr 4.5em 7em 4.5em;
  justify-items: end;
  gap: var(--vr-space-3);
  align-items: center;
  padding: 3px 0;
}

.name {
  justify-self: start;
  max-width: 100%;
  font-size: var(--vr-font-size-sm);
}

.bar {
  justify-self: stretch;
  height: 6px;
  border-radius: 3px;
  background: var(--vr-color-surface-muted);
}

.fill {
  display: block;
  height: 100%;
  border-radius: 3px;
  background: var(--vr-status-running);
}

.note {
  margin-top: var(--vr-space-1);
}

:root[data-vr-viewport='phone'] .role {
  grid-template-columns: auto auto minmax(0, 1fr);
  justify-items: start;
  row-gap: var(--vr-space-1);
}

:root[data-vr-viewport='phone'] .role .name,
:root[data-vr-viewport='phone'] .role .bar {
  grid-column: 1 / -1;
}

:root[data-vr-viewport='phone'] .role .bar {
  order: 1;
}
</style>
