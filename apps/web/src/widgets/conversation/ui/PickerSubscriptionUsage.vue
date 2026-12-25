<script setup lang="ts">
import { computed } from 'vue';
import { hasReportedLimit, limitDurationLabel, type LimitWindow } from '../../../entities/subscription-limits';
import { useI18n } from '../../../shared/lib/i18n/i18n';

const props = defineProps<{ limits: readonly LimitWindow[]; modelLabel: string; summarySize?: number; explicitAmounts?: boolean }>();
const { t, formatNumber, formatDate, formatRelative } = useI18n();
const normal = (value: string) => value.toLowerCase().replace(/[^a-z0-9]/g, '');
const reportedLimits = computed(() => props.limits.filter(hasReportedLimit));

const activePoolKey = computed(() => {
  const model = normal(props.modelLabel);
  if (!model || model === 'default') return undefined;
  return reportedLimits.value.find((row) => row.models.some((m) => normal(m) === model))?.group;
});

const usagePools = computed(() => {
  const map = new Map<string | null, LimitWindow[]>();
  for (const row of reportedLimits.value) {
    const list = map.get(row.group) ?? [];
    list.push(row);
    map.set(row.group, list);
  }
  return [...map.entries()].map(([group, rows]) => ({
    id: group ?? '__account',
    label: group?.replace(/ models$/i, '').replace(/ and /ig, ' / ') ?? t('chat.subscriptionLimits.account'),
    active: activePoolKey.value !== undefined ? group === activePoolKey.value : map.size === 1,
    rows,
  }));
});

function windowPercent(row: LimitWindow): number | null {
  if (row.remainingPercent != null) return Math.max(0, Math.min(100, row.remainingPercent));
  if (row.usedUsd != null && row.limitUsd != null && row.limitUsd > 0) {
    return Math.max(0, Math.min(100, ((row.limitUsd - row.usedUsd) / row.limitUsd) * 100));
  }
  return null;
}

function toneOf(pct: number | null): 'success' | 'warn' | 'danger' | 'info' {
  if (pct == null) return 'info';
  if (pct < 20) return 'danger';
  if (pct < 50) return 'warn';
  return 'success';
}

const tightestWindow = computed(() => {
  const preferred = usagePools.value.filter((p) => p.active);
  const scan = preferred.length ? preferred : usagePools.value;
  let best: { row: LimitWindow; pct: number } | null = null;
  for (const pool of scan) {
    for (const row of pool.rows) {
      const pct = windowPercent(row);
      if (pct == null) continue;
      if (!best || pct < best.pct) best = { row, pct };
    }
  }
  if (best) return best;
  const first = scan[0]?.rows[0];
  return first ? { row: first, pct: null } : null;
});

function formatUsd(value: number): string {
  return formatNumber(value, { style: 'currency', currency: 'USD' });
}

function durationLabel(row: LimitWindow): string {
  return limitDurationLabel(row, t);
}

function windowAmountText(row: LimitWindow): string {
  if (row.remainingPercent != null) {
    return row.remainingPercent > 0 && row.remainingPercent < 0.5 ? '<1%' : `${Math.round(row.remainingPercent)}%`;
  }
  if (row.usedUsd != null && row.limitUsd != null) {
    return `${formatUsd(row.usedUsd)} / ${formatUsd(row.limitUsd)}`;
  }
  if (row.usedUsd != null) return formatUsd(row.usedUsd);
  return '—';
}
function windowAmountLabel(row: LimitWindow): string {
  const amount = windowAmountText(row);
  if (!props.explicitAmounts) return amount;
  return row.remainingPercent !== null ? t('chat.subscriptionLimits.remaining') + ' ' + amount : t('chat.subscriptionLimits.spentOnly', { used: amount });
}
</script>

<template>
  <template v-if="summarySize">
    <span v-if="tightestWindow" class="mini-status tnum">
              <span :class="`tone-${toneOf(tightestWindow.pct)}`">{{ windowAmountText(tightestWindow.row) }}</span>
              <svg v-if="tightestWindow.pct !== null" class="ring-svg" :width="summarySize" :height="summarySize" viewBox="0 0 18 18" fill="none" aria-hidden="true">
                <circle cx="9" cy="9" r="7.5" stroke="var(--vr-color-border-strong)" stroke-width="2" />
                <circle
                  cx="9"
                  cy="9"
                  r="7.5"
                  class="ring-progress"
                  :class="`tone-${toneOf(tightestWindow.pct)}`"
                  :style="{ '--ring-val': String(tightestWindow.pct) }"
                  stroke="currentColor"
                  stroke-width="2"
                  stroke-linecap="round"
                  pathLength="100"
                  :stroke-dasharray="`${tightestWindow.pct} 100`"
                  transform="rotate(-90 9 9)"
                />
              </svg>
            </span>
  </template>
  <div v-else class="usage-body">
            <div v-for="pool in usagePools" :key="pool.id" class="usage-pool">
              <div class="usage-pool-head">
                <span class="usage-pool-title">{{ pool.label }}</span>
                <span v-if="pool.active" class="pool-chip">{{ t('chat.modelPicker.activePool') }}</span>
              </div>
              <div v-for="(row, idx) in pool.rows" :key="`${row.durationMinutes}:${row.resetsAt}:${idx}`" class="usage-window-row">
                <div class="usage-window-left">
                  <span class="usage-window-label">{{ durationLabel(row) }}</span>
                  <span v-if="row.resetsAt !== null" class="usage-window-reset">
                    {{ t('chat.subscriptionLimits.resetsAt', { time: formatDate(row.resetsAt, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' }) }) }}<template v-if="explicitAmounts"> · {{ formatRelative(row.resetsAt, 'short') }}</template>
                  </span>
                </div>
                <div class="usage-window-right tnum">
                  <span :class="`tone-${toneOf(windowPercent(row))}`">{{ windowAmountLabel(row) }}</span>
                  <svg v-if="windowPercent(row) !== null" class="ring-svg" width="22" height="22" viewBox="0 0 22 22" fill="none" aria-hidden="true">
                    <circle cx="11" cy="11" r="9.6" stroke="var(--vr-color-border-strong)" stroke-width="2.4" />
                    <circle
                      cx="11"
                      cy="11"
                      r="9.6"
                      class="ring-progress"
                      :class="`tone-${toneOf(windowPercent(row))}`"
                      :style="{ '--ring-val': String(windowPercent(row)) }"
                      stroke="currentColor"
                      stroke-width="2.4"
                      stroke-linecap="round"
                      pathLength="100"
                      :stroke-dasharray="`${windowPercent(row)} 100`"
                      transform="rotate(-90 11 11)"
                    />
                  </svg>
                </div>
              </div>
            </div>
          </div>
</template>

<style scoped>
.mini-status {
  margin-left: auto;
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: var(--vr-font-size-note);
  font-weight: 600;
}

.tnum {
  font-variant-numeric: tabular-nums;
}

.tone-success { color: var(--vr-color-success); }
.tone-warn { color: var(--vr-status-feedback); }
.tone-danger { color: var(--vr-color-danger); }
.tone-info { color: var(--vr-color-link); }

.ring-svg {
  display: block;
  flex: 0 0 auto;
}

.ring-progress {
  animation: ringDraw var(--vr-motion-slow) var(--vr-motion-ease-emphasized) both;
}

@keyframes ringDraw {
  from { stroke-dasharray: 0 100; }
  to { stroke-dasharray: var(--ring-val, 0) 100; }
}
.usage-body {
  padding: 10px 14px 12px;
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.usage-pool + .usage-pool {
  padding-top: 12px;
  border-top: 1px solid var(--vr-color-border);
}

.usage-pool-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: 4px 6px;
  margin-bottom: 6px;
}

.usage-pool-title {
  font-size: var(--vr-font-size-note);
  font-weight: 600;
  color: var(--vr-color-text-muted);
}

.pool-chip {
  display: inline-flex;
  align-items: center;
  height: 18px;
  padding: 0 6px;
  border-radius: var(--vr-radius-full);
  font-size: var(--vr-font-size-key);
  font-weight: 600;
  background: color-mix(in srgb, var(--vr-color-accent) 16%, transparent);
  color: var(--vr-color-link);
}

.usage-window-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 5px 0;
}

.usage-window-left {
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 1px;
}

.usage-window-label {
  font-size: var(--vr-font-size-control);
  font-weight: 600;
}

.usage-window-reset {
  font-size: var(--vr-font-size-2xs);
  color: var(--vr-color-text-subtle);
}

.usage-window-right {
  display: flex;
  align-items: center;
  gap: 8px;
  flex: 0 0 auto;
  font-size: var(--vr-font-size-control);
  font-weight: 600;
  white-space: nowrap;
}
@media (prefers-reduced-motion: reduce) {
  .ring-progress { animation: none; }
}
:global(:root.vr-reduce-motion) .ring-progress { animation: none; }
</style>
