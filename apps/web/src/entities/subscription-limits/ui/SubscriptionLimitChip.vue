<script setup lang="ts">
import { computed, nextTick, shallowRef, toRef, useId, useTemplateRef } from 'vue';
import { ChevronDown, X } from '../../../shared/ui/icons';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { VButton, VPopover, VProgressBar, vTooltip } from '../../../shared/ui/kit';
import { useSubscriptionLimits, type LimitWindow } from '../model/limits';

const { t, formatNumber, formatDate } = useI18n();
const props = defineProps<{ provider: string | null | undefined; placement: 'inline' | 'option' | 'selected'; model?: string }>();
const titleId = useId();
const detailsOpen = shallowRef(false);
const chip = useTemplateRef<HTMLElement>('quotaChip');
const closeButton = useTemplateRef<{ $el: HTMLElement }>('quotaClose');
let anchor: HTMLElement | null = null;
function toggleQuota(event: MouseEvent) {
  const trigger = event.currentTarget as HTMLElement;
  popover.value?.toggle(event);
  anchor = trigger;
}
function open() {
  const trigger = chip.value?.querySelector<HTMLButtonElement>('.quota-number');
  if (!trigger) return false;
  anchor = trigger;
  popover.value?.show(new Event('click'), trigger);
  return true;
}
defineExpose({ open });
function focusDetails() {
  detailsOpen.value = true;
  void nextTick(() => closeButton.value?.$el.focus());
}
function onDetailsHide() { detailsOpen.value = false; }
function closeQuota() { popover.value?.hide(); anchor?.focus(); }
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
  return percent.length ? percent : compact.value.filter(row => row.durationMinutes === 1440 && row.usedUsd != null);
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
    case 0: return t('chat.subscriptionLimits.periodUnknown');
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
  <div v-else-if="visible.length" ref="quotaChip" class="quota" :data-placement="placement" :data-grouped="(showEveryGroup && !groupedSummary) || undefined" :aria-label="t('chat.subscriptionLimits.title')" role="group" data-testid="quota-chip">
    <VButton
      v-if="groupedSummary"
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
      <div class="details" data-testid="quota-details">
        <div class="quota-heading">
          <b :id="titleId">{{ t('chat.subscriptionLimits.title') }}</b>
          <VButton ref="quotaClose" type="button" class="vr-compact-icon" severity="secondary" text size="small" :aria-label="t('common.close')" data-testid="quota-close" @click="closeQuota">
            <template #icon><X :size="14" aria-hidden="true" /></template>
          </VButton>
        </div>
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
