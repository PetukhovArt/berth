<script setup lang="ts">
import { computed, nextTick, shallowRef, toRef, useId, useTemplateRef } from 'vue';
import { ChevronDown, X } from '../../../shared/ui/icons';
import { getClaudeProfileStatus, isClaudeProfile } from '../../../shared/api/providers';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { VButton, VPopover, VProgressBar, vTooltip } from '../../../shared/ui/kit';
import { hasReportedLimit, useSubscriptionLimits, type LimitWindow } from '../model/limits';

const { t, formatNumber, formatDate } = useI18n();
const props = defineProps<{ provider: string | null | undefined; placement: 'inline' | 'option' | 'selected' | 'compact' | 'meter'; view?: 'auto' | 'summary' | 'table'; model?: string; contextMissing?: boolean }>();
const titleId = useId();
const detailsOpen = shallowRef(false);
const chip = useTemplateRef<HTMLElement>('quotaChip');
const details = useTemplateRef<HTMLElement>('details');
const closeButton = useTemplateRef<{ $el: HTMLElement }>('quotaClose');
let anchor: HTMLElement | null = null;
function toggleQuota(event: MouseEvent) {
  const trigger = event.currentTarget as HTMLElement;
  popover.value?.toggle(event);
  anchor = trigger;
}
const triggerButton = () => chip.value?.querySelector<HTMLButtonElement>('.quota-number');
function open() {
  const trigger = triggerButton();
  if (!trigger?.getClientRects().length) return false;
  anchor = trigger;
  popover.value?.show(new Event('click'), trigger);
  return true;
}

function focusDetails() {
  detailsOpen.value = true;
  void nextTick(() => closeButton.value?.$el.focus());
}
function onDetailsHide() { detailsOpen.value = false; }
function closeQuota() { popover.value?.hide(); anchor?.focus(); }
function closeForHandoff() {
  const active = document.activeElement;
  if (!detailsOpen.value) return !!active && active === triggerButton();
  const restoreFocus = active === anchor || (!!active && details.value?.contains(active) === true);
  anchor = null;
  popover.value?.hide();
  return restoreFocus;
}
function focusTrigger() {
  const trigger = triggerButton();
  if (!trigger?.getClientRects().length) return false;
  trigger.focus({ preventScroll: true });
  return true;
}
const popover = useTemplateRef<InstanceType<typeof VPopover>>('popover');
const windows = useSubscriptionLimits(toRef(props, 'provider'));
const normal = (value: string) => value.toLowerCase().replace(/[^a-z0-9]/g, '');
const groups = computed(() => new Set(windows.value.map(row => row.group)));
const modelGroup = computed(() => {
  const model = normal(props.model ?? '');
  if (!model || model === 'default') return undefined;
  return windows.value.find(row => row.models.some(name => normal(name) === model))?.group;
});
const showEveryGroup = computed(() => /^antigravity(?:-profile-|$)/.test(props.provider?.replace(/^acp:/, '') ?? '')
  && windows.value.some(row => row.group));
const compact = computed(() => {
  if (showEveryGroup.value) return windows.value;
  if (modelGroup.value) return windows.value.filter(row => row.group === modelGroup.value);
  const primary = windows.value.filter(row => row.group == null);
  return primary.length ? primary : windows.value;
});
const severalGroups = computed(() => !showEveryGroup.value && groups.value.size > 1 && modelGroup.value === undefined && !groups.value.has(null));
const groupTitle = (group: string | null) => group?.replace(/ models$/i, '').replace(/ and /ig, ' / ');
const showGroup = (row: LimitWindow) => !showEveryGroup.value && groups.value.size > 1 && modelGroup.value == null && !!row.group;
const keyOf = (row: LimitWindow, index: number) => [row.group, row.durationMinutes, row.resetsAt, index].join(':');
const visible = computed(() => {
  const percent = compact.value.filter(row => row.remainingPercent != null);
  return percent.length ? percent : compact.value.filter(row => row.usedUsd != null);
});
const groupRows = computed(() => {
  const values = new Map<string, LimitWindow[]>();
  for (const row of visible.value) {
    if (!row.group) continue;
    const windows = values.get(row.group) ?? [];
    windows.push(row);
    values.set(row.group, windows);
  }
  return [...values].map(([id, windows]) => ({ id, title: groupTitle(id), windows }));
});
const groupedSummary = computed(() => showEveryGroup.value && props.placement === 'inline');
const summaryRows = computed(() => groupRows.value.map(group => {
  const row = group.windows.reduce((tightest, current) => {
    const currentLeft = current.remainingPercent ?? Infinity;
    const tightestLeft = tightest.remainingPercent ?? Infinity;
    return currentLeft < tightestLeft || (currentLeft === tightestLeft && current.durationMinutes > tightest.durationMinutes)
      ? current
      : tightest;
  });
  return { id: group.id, title: group.title, row };
}));
const duration = (row: LimitWindow) => {
  switch (row.durationMinutes) {
    case 0: return t('chat.subscriptionLimits.unknownPeriod');
    case 300: return t('chat.subscriptionLimits.fiveHours');
    case 1440: return t('chat.subscriptionLimits.oneDay');
    case 10080: return t('chat.subscriptionLimits.sevenDays');
    case 43200: return t('chat.subscriptionLimits.month');
    default: return row.durationMinutes % 60 === 0
      ? t('chat.subscriptionLimits.hours', { n: row.durationMinutes / 60 })
      : t('chat.subscriptionLimits.minutes', { n: row.durationMinutes });
  }
};
const shortDuration = (row: LimitWindow) => row.durationMinutes === 10080
  ? t('chat.subscriptionLimits.weekShort')
  : duration(row);
const formatUsd = (value: number) => formatNumber(value, { style: 'currency', currency: 'USD' });
const amount = (row: LimitWindow) => row.remainingPercent != null ? (row.remainingPercent > 0 && row.remainingPercent < 0.5 ? '<1%' : Math.round(row.remainingPercent) + '%') : row.usedUsd != null ? formatUsd(row.usedUsd) : '';
const tone = (row: LimitWindow) => row.remainingPercent == null ? 'info' : row.remainingPercent < 20 ? 'danger' : row.remainingPercent < 50 ? 'warn' : 'success';
const chipText = (row: LimitWindow) => [showGroup(row) ? groupTitle(row.group) : undefined, duration(row), amount(row)].filter(Boolean).join(' · ');
const windowLabel = (row: LimitWindow) => (row.group ? groupTitle(row.group) + ' · ' : '') + duration(row) + ' · ' + (row.remainingPercent != null ? t('chat.subscriptionLimits.remaining') + ' ' + amount(row) : t('chat.subscriptionLimits.spentOnly', { used: amount(row) }));
const availableRows = computed(() => windows.value.filter(hasReportedLimit));
const knownProvider = computed(() => /^(claude|codex|grok|antigravity)(?:-profile-|$)/.test(props.provider?.replace(/^acp:/, '') ?? ''));
const compactGroups = computed(() => {
  const pools = new Map<string | null, LimitWindow[]>();
  for (const row of availableRows.value) {
    const pool = pools.get(row.group);
    if (pool) pool.push(row); else pools.set(row.group, [row]);
  }
  return [...pools].sort(([a], [b]) => Number(b === modelGroup.value) - Number(a === modelGroup.value))
    .map(([group, rows]) => ({ group, rows, label: groupTitle(group ?? null) ?? t('chat.subscriptionLimits.account') }));
});
const glancePools = computed(() => {
  const pools = compactGroups.value;
  const exact = pools.find(pool => modelGroup.value != null && pool.group === modelGroup.value);
  const account = pools.find(pool => pool.group === null);
  return exact ? (account ? [account, exact] : [exact]) : pools;
});
const short = (row: LimitWindow) => row.durationMinutes > 0 && row.durationMinutes < 1440;
const glance = computed(() => glancePools.value.map(pool => {
  const entries = pool.rows.map(row => ({ label: shortDuration(row), text: row.remainingPercent == null ? t('chat.subscriptionLimits.spentOnly', { used: amount(row) }) : amount(row), tone: tone(row) }));
  return { ...pool, entries };
}));
const glanceRings = computed(() => {
  if (glancePools.value.length !== 1) return [];
  const rows = glancePools.value[0]!.rows;
  const shorts = rows.filter(short);
  const weeks = rows.filter(row => row.durationMinutes === 10080);
  const outer = shorts.length === 1 ? shorts[0] : (!shorts.length && !weeks.length && rows.length === 1 ? rows[0] : undefined);
  const inner = weeks.length === 1 ? weeks[0] : undefined;
  return [outer, inner];
});
const combinedUnknown = computed(() => !!props.contextMissing && !availableRows.value.length);
const missingDetail = computed(() => {
  const pools = glancePools.value;
  if (!pools.length) return t('chat.subscriptionLimits.notReported');
  if (pools.every(p => !p.rows.some(short)) && pools.some(p => p.rows.some(r => r.durationMinutes === 10080))) return t('chat.quick.noHourly');
  if (pools.every(p => !p.rows.some(r => r.durationMinutes === 10080)) && pools.some(p => p.rows.some(short))) return t('chat.quick.noWeekly');
  return '';
});
const glanceHint = computed(() => {
  if (combinedUnknown.value) return t('chat.quick.bothMissing');
  if (!availableRows.value.length) return t('chat.subscriptionLimits.notReported');
  return [t('chat.quick.quotaLeft'), ...glancePools.value.flatMap(pool => pool.rows.map(windowLabel)), missingDetail.value].filter(Boolean).join(' · ');
});
const periods = computed(() => [...new Map(availableRows.value.map(row => [row.durationMinutes, row])).values()].sort((a, b) => a.durationMinutes - b.durationMinutes));
const hasData = computed(() => availableRows.value.length > 0);
const matrixShown = computed(() => props.view === 'table' || (props.view === 'auto' && periods.value.length > 1 && compactGroups.value.length > 1));
defineExpose({ open, closeForHandoff, focusTrigger, hasData, matrixShown, supportsMeter: knownProvider });
const primary = computed(() => {
  if (compactGroups.value.length < 2) return availableRows.value.slice(0, 3);
  return compactGroups.value.slice(0, 3).map(({ rows }) => {
    const ratios = rows.filter(row => row.remainingPercent != null);
    return ratios.length ? ratios.reduce((best, row) => (row.remainingPercent ?? Infinity) < (best.remainingPercent ?? Infinity) ? row : best) : rows[0]!;
  });
});
const hasCommonPeriod = computed(() => primary.value.length > 0 && primary.value.every(row => row.durationMinutes === primary.value[0]?.durationMinutes));
const digestTitle = computed(() => {
  const values = matrixShown.value ? availableRows.value : primary.value;
  const kind = values.every(row => row.remainingPercent != null) ? 'available' : values.every(row => row.remainingPercent == null) ? 'spend' : 'shortTitle';
  return t(`chat.subscriptionLimits.${kind}`);
});
const mixedUnits = computed(() => availableRows.value.some(row => row.remainingPercent == null) && availableRows.value.some(row => row.remainingPercent != null));
const annotatedAmount = (row: LimitWindow) => !mixedUnits.value ? amount(row) : row.remainingPercent != null
  ? t('chat.subscriptionLimits.percentLeft', { n: amount(row) })
  : t('chat.subscriptionLimits.spentOnly', { used: amount(row) });
const cellLabel = (row: LimitWindow) => [
  (compactGroups.value.length > 1 || row.group) ? groupTitle(row.group) ?? t('chat.subscriptionLimits.account') : null,
  hasCommonPeriod.value && primary.value.length > 1 && compactGroups.value.length > 1 ? null : duration(row),
].filter(Boolean).join(' · ');
const poolSummaryPeriod = computed(() => hasCommonPeriod.value && primary.value.length > 1 && compactGroups.value.length > 1 ? duration(primary.value[0]!) : '');
const source = computed(() => {
  const id = (props.provider ?? '').replace(/^acp:/, '');
  if (isClaudeProfile(id) && getClaudeProfileStatus(id)?.gateway) return 'OmniStat';
  return id.replace(/-profile-.+$/, '').replace(/^claude$/, 'Claude').replace(/^grok$/, 'Grok').replace(/^codex$/, 'Codex').replace(/^antigravity$/, 'Antigravity');
});
</script>

<template>
  <span v-if="visible.length && placement === 'option'" class="option" :data-grouped="showEveryGroup || undefined" data-testid="quota-agent-option">
    <template v-if="showEveryGroup">
      <span v-for="group in groupRows" :key="group.id" class="quota-group" data-testid="quota-model-group">
        <span class="group-label">{{ group.title }}</span>
        <span v-for="(row, index) in group.windows" :key="keyOf(row, index)" :data-weekly="row.durationMinutes === 10080 || undefined" :data-tone="tone(row)" :aria-label="windowLabel(row)" class="window">{{ chipText(row) }}</span>
      </span>
    </template>
    <span v-else-if="severalGroups">{{ t('chat.subscriptionLimits.groupCount', { n: groups.size }) }}</span>
    <template v-else>
      <span v-for="(row, index) in visible" :key="keyOf(row, index)" :data-tone="tone(row)" :aria-label="windowLabel(row)" class="window">{{ chipText(row) }}</span>
    </template>
  </span>
  <div v-else-if="((placement === 'compact' || placement === 'meter') ? knownProvider || availableRows.length : visible.length)" ref="quotaChip" class="quota" :data-placement="placement" :data-grouped="(placement !== 'meter' && showEveryGroup && !groupedSummary) || undefined"  :aria-label="t('chat.subscriptionLimits.title')" role="group" data-testid="quota-chip">
    <template v-if="placement === 'meter'">
      <VButton type="button" unstyled class="quota-number glance" aria-haspopup="dialog" :aria-expanded="detailsOpen"
        :aria-label="glanceHint" v-tooltip="glanceHint"
        data-testid="composer-quota" @click="toggleQuota">
        <svg v-if="combinedUnknown" class="glance-ring" viewBox="0 0 18 18" fill="none" stroke="currentColor" aria-hidden="true">
          <circle cx="9" cy="9" r="6.8" stroke-width="1.3"/><path d="M5 9h8" stroke-width="1.5"/>
        </svg>
        <svg v-else class="glance-ring" viewBox="0 0 18 18" fill="none" aria-hidden="true">
          <circle v-for="(r,i) in [7.6,4.7]" :key="'track'+i" cx="9" cy="9" :r="r" class="track" stroke-width="1.8" :stroke-dasharray="glanceRings[i]?.remainingPercent == null ? '2 2' : undefined"/>
          <template v-for="(row,i) in glanceRings" :key="i">
            <circle v-if="row?.remainingPercent != null" class="window" :data-tone="tone(row)" cx="9" cy="9" :r="i === 0 ? 7.6 : 4.7" stroke-width="1.8"
              stroke="currentColor" pathLength="100" :stroke-dasharray="Math.min(100, Math.max(0, row.remainingPercent)) + ' 100'" transform="rotate(-90 9 9)"/>
          </template>
        </svg>
        <span v-if="combinedUnknown">{{ t('chat.quick.usageUnknown') }}</span>
        <span v-else-if="!glance.length" class="glance-empty">—</span>
        <span v-else class="glance-values">
          <span v-for="pool in glance" :key="pool.group ?? ''" class="glance-pool">
            <span v-if="glance.length > 1" class="glance-name">{{ pool.label }}:</span>
            <span v-for="(entry,i) in pool.entries" :key="i" class="glance-entry"><span>{{ entry.label }}</span><b class="window" :data-tone="entry.tone">{{ entry.text }}</b></span>
          </span>
        </span>
      </VButton>
    </template>
    <template v-else-if="placement === 'compact'">
      <VButton v-if="availableRows.length" class="quota-number dashboard" text severity="secondary" size="small"
        aria-haspopup="dialog" :aria-expanded="detailsOpen" :aria-label="t('chat.subscriptionLimits.details') + ': ' + availableRows.map(windowLabel).join('; ')"
        data-testid="quota-summary" @click="toggleQuota">
        <span v-if="!matrixShown || periods.length > 3" class="dashboard-title">
          <span>{{ digestTitle }}<template v-if="!matrixShown && poolSummaryPeriod"> · {{ poolSummaryPeriod }}</template></span>
          <ChevronDown :size="12" aria-hidden="true" />
        </span>
        <span v-if="!matrixShown" class="digest">
          <span v-for="(row, index) in primary" :key="keyOf(row,index)" class="digest-cell" data-testid="quota-summary-group">
            <span class="metric-name">{{ cellLabel(row) }}</span>
            <b class="window" :data-tone="tone(row)">{{ annotatedAmount(row) }}</b>
          </span>
          <span v-if="compactGroups.length > 3" class="metric-name">+{{ compactGroups.length - 3 }}</span>
        </span>
        <span v-else-if="periods.length <= 3" class="matrix" :style="{ '--periods': periods.length }" data-testid="quota-matrix">
          <span class="matrix-kind">{{ digestTitle }} <ChevronDown :size="12" aria-hidden="true" /></span>
          <span v-for="period in periods" :key="period.durationMinutes" class="period">{{ duration(period) }}</span>
          <template v-for="pool in compactGroups" :key="pool.group ?? ''">
            <span class="metric-name">{{ pool.label }}</span>
            <span v-for="period in periods" :key="period.durationMinutes" class="matrix-value">
              <template v-if="pool.rows.some(row => row.durationMinutes === period.durationMinutes)">
                <b v-for="(row, index) in pool.rows.filter(row => row.durationMinutes === period.durationMinutes)" :key="keyOf(row,index)" class="window" :data-tone="tone(row)">{{ annotatedAmount(row) }}</b>
              </template>
              <span v-else aria-hidden="true">–</span>
            </span>
          </template>
        </span>
        <span v-else class="extended" data-testid="quota-matrix">
          <span v-for="(row,index) in availableRows" :key="keyOf(row,index)" class="digest-cell">
            <span class="metric-name">{{ [groupTitle(row.group),duration(row)].filter(Boolean).join(' · ') }}</span>
            <b class="window" :data-tone="tone(row)">{{ annotatedAmount(row) }}</b>
          </span>
        </span>
      </VButton>
      <span v-else class="no-quota">{{ t('chat.subscriptionLimits.shortTitle') }} · {{ t('chat.subscriptionLimits.missing') }}</span>
    </template>
    <VButton
      v-else-if="groupedSummary"
      type="button"
      class="quota-number quota-summary"
      size="small"
      severity="secondary"
      outlined
      aria-haspopup="dialog"
      :aria-expanded="detailsOpen"
      :aria-label="t('chat.subscriptionLimits.details') + ': ' + summaryRows.map(({ row }) => windowLabel(row)).join('; ')"
      data-testid="quota-summary"
      @click="toggleQuota"
    >
      <span class="summary-groups">
        <span v-for="group in summaryRows" :key="group.id" class="summary-group" data-testid="quota-summary-group">
          <span>{{ group.title?.replace(/\s*\/\s*/g, '/') }}</span>
          <span class="summary-period">
            <span>{{ shortDuration(group.row) }}</span>
            <b class="window" :data-tone="tone(group.row)">{{ amount(group.row) }}</b>
          </span>
        </span>
      </span>
      <ChevronDown :size="12" aria-hidden="true" />
    </VButton>
    <template v-else-if="showEveryGroup">
      <div v-for="group in groupRows" :key="group.id" class="quota-group" data-testid="quota-model-group">
        <span class="group-label">{{ group.title }}</span>
        <VButton v-for="(row, index) in group.windows" :key="keyOf(row, index)" :data-weekly="row.durationMinutes === 10080 || undefined" v-tooltip="windowLabel(row)"
          type="button" class="window quota-number" size="small" severity="secondary" text
          :label="chipText(row)" :data-tone="tone(row)" :aria-label="windowLabel(row)" aria-haspopup="dialog"
          data-testid="quota-window" @click="toggleQuota" />
      </div>
    </template>
    <VButton v-else-if="severalGroups" type="button" class="window quota-number" size="small" severity="secondary" text
      :label="t('chat.subscriptionLimits.shortTitle')" :aria-label="t('chat.subscriptionLimits.details')"
      aria-haspopup="dialog" data-testid="quota-window" @click="toggleQuota" />
    <template v-else>
      <VButton
        v-for="(row, index) in visible"
        :key="keyOf(row, index)"
        v-tooltip="windowLabel(row)"
        type="button"
        class="window quota-number"
        size="small"
        severity="secondary"
        text
        :label="chipText(row)"
        :data-tone="tone(row)"
        :aria-label="windowLabel(row)"
        aria-haspopup="dialog"
        data-testid="quota-window"
        @click="toggleQuota"
      />
    </template>
    <VPopover ref="popover" append-to="body" :aria-labelledby="titleId" @show="focusDetails" @hide="onDetailsHide">
      <div ref="details" class="details" data-testid="quota-details" @keydown.esc.stop.prevent="closeQuota">
        <div class="quota-heading">
          <b :id="titleId">{{ t('chat.subscriptionLimits.title') }}</b>
          <VButton ref="quotaClose" type="button" class="vr-compact-icon" severity="secondary" text size="small" :aria-label="t('common.close')" data-testid="quota-close" @click="closeQuota">
            <template #icon><X :size="14" aria-hidden="true" /></template>
          </VButton>
        </div>
        <small v-if="contextMissing && !combinedUnknown" data-testid="quota-missing-context">{{ t('chat.quick.contextMissing') }}</small>
        <small v-if="missingDetail" data-testid="quota-unreported">{{ combinedUnknown ? t('chat.quick.bothMissing') : missingDetail }}</small>
        <small v-if="source" class="source" data-testid="quota-source">{{ t('chat.subscriptionLimits.source') }}: {{ source }}</small>
        <div v-for="(row, index) in windows" :key="keyOf(row, index)" class="quota-row" :data-low="row.remainingPercent != null && row.remainingPercent < 20">
          <div class="window-line"><span>{{ row.group ? groupTitle(row.group) + ' · ' : '' }}{{ duration(row) }}</span><b v-if="row.remainingPercent != null">{{ amount(row) }}</b></div>
          <VProgressBar v-if="row.remainingPercent !== null" :value="row.remainingPercent" :label="windowLabel(row)" :severity="tone(row)" class="bar" />
          <small v-if="row.usedUsd != null">{{ row.limitUsd != null ? t('chat.subscriptionLimits.spent', { used: formatUsd(row.usedUsd), limit: formatUsd(row.limitUsd) }) : t('chat.subscriptionLimits.spentOnly', { used: formatUsd(row.usedUsd) }) }}</small>
          <small v-if="row.resetsAt !== null">{{ t('chat.subscriptionLimits.resetsAt', { time: formatDate(row.resetsAt, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' }) }) }}</small>
        </div>
      </div>
    </VPopover>
  </div>
</template>
<style scoped>
.quota { display: flex; flex-wrap: wrap; align-items: center; flex: 0 1 auto; min-width: 0; gap: var(--vr-space-1); }
.quota[data-placement='meter'] { display: flex; max-width: 100%; }
.quota .glance { display: inline-flex; align-items: center; gap: 5px; max-width: 100%; min-height: 24px; padding: 2px 3px; border: 0; border-radius: 4px; background: transparent; cursor: pointer; color: var(--vr-color-text-muted); font: inherit; font-size: var(--vr-font-size-xs); line-height: 1.3; text-align: start; font-variant-numeric: tabular-nums; }
.glance:hover, .glance:focus-visible { background: var(--vr-color-surface-muted); color: var(--vr-color-text); }
.glance:focus-visible { outline: 1px solid var(--vr-color-focus); }
.glance-ring { flex: 0 0 17px; width: 17px; height: 17px; }
.glance-ring .track { stroke: var(--vr-color-border-strong); }
.glance-values { min-width: 0; display: flex; align-items: baseline; flex-wrap: wrap; column-gap: 9px; }
.glance-pool { display: inline-flex; align-items: baseline; flex-wrap: wrap; column-gap: 7px; }
.glance-entry { white-space: nowrap; display: inline-flex; gap: 3px; }
.glance-empty { font-weight: 600; }
@container voice-composer (width < 420px) {
  .quota .glance { flex-wrap: wrap; }
  .glance-values, .glance-pool { max-width: 100%; }
  .glance-entry { max-width: 100%; }
}
.quota[data-placement='compact'] { display: block; min-width: 0; width: 100%; }
.quota .dashboard {
  display: grid; width: 100%; height: auto; gap: var(--vr-space-1); justify-content: stretch; white-space: normal;
  padding: var(--vr-space-1) var(--vr-space-2); text-align: start;
  border-radius: var(--vr-radius-control); background: var(--vr-color-surface-muted);
  font-size: var(--vr-font-size-xs); line-height: 1.25;
}
.dashboard-title { display: flex; justify-content: space-between; align-items: center; gap: var(--vr-space-2); color: var(--vr-color-text-subtle); }
.digest { display: flex; flex-wrap: wrap; column-gap: var(--vr-space-3); row-gap: var(--vr-space-1); }
.digest-cell { max-width: 100%; display: inline-flex; align-items: baseline; gap: var(--vr-space-1); min-width: 0; }
.metric-name { min-width: 0; overflow-wrap: anywhere; color: var(--vr-color-text); font-weight: normal; }
.matrix { display: grid; grid-template-columns: minmax(0, 1fr) repeat(var(--periods), minmax(0, auto)); gap: var(--vr-space-1) var(--vr-space-2); align-items: baseline; }
.period, .matrix-value { justify-self: end; text-align: end; }
.period { color: var(--vr-color-text-muted); font-weight: 600; }
.matrix-kind { display: inline-flex; align-items: center; gap: var(--vr-space-1); color: var(--vr-color-text-muted); }
.matrix-value { display: flex; gap: var(--vr-space-1); flex-wrap: wrap; justify-content: flex-end; color: var(--vr-color-text-subtle); }
.extended { display: grid; gap: var(--vr-space-1); }
.no-quota { display: block; color: var(--vr-color-text-subtle); padding: var(--vr-space-1) var(--vr-space-2); font-size: var(--vr-font-size-xs); }
.source { overflow-wrap: anywhere; }
.option { display: inline-flex; gap: var(--vr-space-1); align-items: baseline; flex-wrap: wrap; justify-content: flex-end; margin-inline-start: auto; font-size: var(--vr-font-size-xs); white-space: nowrap; }
.quota[data-grouped='true'], .option[data-grouped='true'] { display: grid; justify-items: stretch; gap: var(--vr-space-1); }
.option[data-grouped='true'] { margin-inline-start: 0; width: 100%; }
.quota-group { display: grid; grid-template-columns: minmax(0, 1fr) repeat(2, minmax(4.5rem, 1fr)); align-items: baseline; column-gap: var(--vr-space-2); min-width: 0; }
.quota-group .window { justify-self: end; }
.quota-group [data-weekly="true"] { grid-column: 3; }
.group-label { color: var(--vr-color-text-muted); font-size: var(--vr-font-size-xs); white-space: normal; }
.window { font-variant-numeric: tabular-nums; white-space: nowrap; font-weight: 600; }
.details small { color: var(--vr-color-text-muted); }
.quota-number { padding-inline: var(--vr-space-1); flex: none; }
.quota-summary {
  flex: 0 1 auto;
  min-width: 0;
  gap: var(--vr-space-1);
  height: auto;
  min-height: var(--vr-size-control);
  padding-inline: var(--vr-space-2);
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
}
.summary-groups, .summary-group, .summary-period {
  display: inline-flex;
  align-items: baseline;
  gap: var(--vr-space-1);
}
.summary-groups { flex-wrap: wrap; }
.summary-group { color: var(--vr-color-text-muted); white-space: nowrap; }
.summary-group + .summary-group {
  border-inline-start: 1px solid var(--vr-color-border-strong);
  padding-inline-start: var(--vr-space-2);
  margin-inline-start: var(--vr-space-1);
}
.quota-summary > svg { flex: 0 0 auto; }

.window[data-tone='success'] { color: var(--vr-color-success); }
.window[data-tone='warn'] { color: var(--vr-status-feedback); }
.window[data-tone='danger'] { color: var(--vr-color-danger); }
.details { display: grid; gap: var(--vr-space-3); width: min(320px, 72vw); padding: var(--vr-space-1); }
.quota-heading { display: flex; align-items: center; justify-content: space-between; gap: var(--vr-space-3); }
.quota-row { display: grid; gap: var(--vr-space-1); }
.quota-row[data-low='true'] .window-line b { color: var(--vr-color-danger); }
.bar { height: 5px; }
.window-line { display: grid; grid-template-columns: minmax(0, 1fr) auto; align-items: baseline; gap: var(--vr-space-3); font-size: var(--vr-font-size-xs); }
.window-line b { justify-self: end; white-space: nowrap; font-variant-numeric: tabular-nums; }
</style>
