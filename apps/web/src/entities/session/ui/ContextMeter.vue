<script setup lang="ts">
import { computed } from 'vue';
import { vTooltip } from '../../../shared/ui/kit';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import type { ContextFill } from '../model/berth';

const HIGH_PERCENT = 75;
const FULL_PERCENT = 90;

const props = defineProps<{ fill: ContextFill; bar?: boolean }>();
const { t, formatNumber } = useI18n();

const percent = computed(() => Math.min(100, Math.round((props.fill.used / props.fill.size) * 100)));
const tone = computed(() => (percent.value >= FULL_PERCENT ? 'full' : percent.value >= HIGH_PERCENT ? 'high' : undefined));
const compact = (value: number) => formatNumber(value, { notation: 'compact', maximumFractionDigits: 1 });
const share = computed(() => t('agents.context.percent', { percent: percent.value }));
const tokens = computed(() => t('agents.context.tokens', { used: compact(props.fill.used), size: compact(props.fill.size) }));
const tooltip = computed(() => {
  const { used, size, window: modelWindow, compact_at: compactAt } = props.fill;
  const params = { percent: percent.value, used: formatNumber(used), size: formatNumber(size) };
  if (!modelWindow) return t('agents.context.tooltip', params);
  if (!compactAt) return t('agents.context.modelWindowTooltip', { ...params, window: formatNumber(modelWindow) });
  return t('agents.context.compactTooltip', { ...params, window: formatNumber(modelWindow), compactAt: formatNumber(compactAt) });
});
</script>

<template>
  <span v-tooltip="tooltip" class="context-meter" :data-tone="tone" role="meter" :aria-valuenow="percent" aria-valuemin="0" aria-valuemax="100" :aria-label="tooltip" data-testid="context-meter">
    <span v-if="bar" class="bar" aria-hidden="true"><span class="fill" :style="{ width: `${percent}%` }" /></span>{{ share }}<span v-if="!bar" class="tokens">{{ tokens }}</span>
  </span>
</template>

<style scoped>
.context-meter {
  display: inline-flex;
  flex: none;
  align-items: center;
  gap: 0.3em;
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
}

.bar {
  display: inline-flex;
  width: 36px;
  height: 4px;
  overflow: hidden;
  background: var(--vr-color-border-strong);
  border-radius: var(--vr-radius-full);
}

.fill {
  background: currentColor;
}

.context-meter[data-tone='high'] {
  color: var(--vr-status-limit);
}

.context-meter[data-tone='full'] {
  color: var(--vr-color-danger);
}
</style>
