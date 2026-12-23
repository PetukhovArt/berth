<script setup lang="ts">
import { computed, nextTick, shallowRef, useId, useTemplateRef } from 'vue';
import { VButton, VPopover, vTooltip } from '../../../shared/ui/kit';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import type { ContextFill } from '../model/berth';

const HIGH_PERCENT = 75;
const FULL_PERCENT = 90;

const props = defineProps<{ fill: ContextFill | null; interactive?: boolean; bar?: boolean; compact?: boolean; iconOnly?: boolean }>();
const { t, formatNumber } = useI18n();

const valid = computed(() => props.fill && Number.isFinite(props.fill.used) && props.fill.used >= 0 && Number.isFinite(props.fill.size) && props.fill.size > 0 ? props.fill : null);
const popover = useTemplateRef<InstanceType<typeof VPopover>>('ctxDetails');
const trigger = useTemplateRef<{ $el: HTMLButtonElement }>('ctxButton');
const detailId = useId();
const detail = useTemplateRef<HTMLElement>('detail');
const detailOpen = shallowRef(false);
function didOpen() { detailOpen.value = true; void nextTick(() => detail.value?.focus()); }
function closeDetail() { popover.value?.hide(); trigger.value?.$el.focus(); }
const percent = computed(() => valid.value ? Math.min(100, Math.round(valid.value.used / valid.value.size * 100)) : 0);
const tone = computed(() => (percent.value >= FULL_PERCENT ? 'full' : percent.value >= HIGH_PERCENT ? 'high' : undefined));
const compactNumber = (value: number) => formatNumber(value, { notation: 'compact', maximumFractionDigits: 1 });
const share = computed(() => t('agents.context.percent', { percent: percent.value }));
const tokens = computed(() => t('agents.context.tokens', { used: compactNumber(valid.value?.used ?? 0), size: compactNumber(valid.value?.size ?? 0) }));
const tooltip = computed(() => {
  if (!valid.value) return t('chat.quick.contextMissing');
  const { used, size, window: modelWindow, compact_at: compactAt } = valid.value;
  const params = { percent: percent.value, used: formatNumber(used), size: formatNumber(size) };
  if (!modelWindow) return t('agents.context.tooltip', params);
  if (!compactAt) return t('agents.context.modelWindowTooltip', { ...params, window: formatNumber(modelWindow) });
  return t('agents.context.compactTooltip', { ...params, window: formatNumber(modelWindow), compactAt: formatNumber(compactAt) });
});
</script>

<template>
  <template v-if="interactive">
    <VButton ref="ctxButton" type="button" unstyled class="context-meter context-trigger" :class="{ 'icon-only': iconOnly }" :data-tone="valid ? tone : undefined" :data-unknown="!valid || undefined"
      v-tooltip="tooltip" aria-haspopup="dialog" :aria-label="tooltip" :aria-controls="detailOpen ? detailId : undefined" :aria-expanded="detailOpen" data-testid="composer-context" @click="popover?.toggle($event)" @keydown.esc="popover?.hide()">
      <span class="ring" :style="{ '--context-fill': percent + '%' }" aria-hidden="true" />
      <strong v-if="!iconOnly">{{ valid ? share : '—' }}</strong>
    </VButton>
    <VPopover ref="ctxDetails" :aria-label="t('chat.quick.context')" @show="didOpen" @hide="detailOpen = false">
      <div :id="detailId" ref="detail" class="context-details" tabindex="-1" data-testid="composer-context-detail" @keydown.esc.stop.prevent="closeDetail">{{ tooltip }}</div>
    </VPopover>
  </template>
  <span v-else-if="valid" v-tooltip="tooltip" class="context-meter" :data-tone="tone" role="meter" :aria-valuenow="percent" aria-valuemin="0" aria-valuemax="100" :aria-label="tooltip" data-testid="context-meter">
    <span v-if="compact" class="ring" :style="{ '--context-fill': `${percent}%` }" aria-hidden="true" />
    <span v-else-if="bar" class="bar" aria-hidden="true"><span class="fill" :style="{ width: `${percent}%` }" /></span>
    {{ share }}<span v-if="!compact && !bar">{{ tokens }}</span>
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

.context-trigger { box-sizing: border-box; padding: 2px 3px; margin: 0; min-width: 24px; min-height: 24px; justify-content: center; color: var(--vr-color-text-muted); background: transparent; border: 0; font-family: inherit; border-radius: 4px; cursor: pointer; }
.context-trigger.icon-only { gap: 0; padding: 2px; }
.context-trigger.icon-only .ring { width: 16px; }
.context-trigger:hover, .context-trigger:focus-visible { background: var(--vr-color-surface-muted); color: var(--vr-color-text); }
.context-trigger:focus-visible { outline: 1px solid var(--vr-color-focus); }
.context-trigger strong { color: var(--vr-color-text); font-weight: 600; }
.context-trigger .ring {
  width: 14px;
  color: var(--vr-color-focus);
  background: conic-gradient(currentColor var(--context-fill), color-mix(in srgb, currentColor 30%, var(--vr-color-border-strong)) 0);
}
.context-trigger[data-tone] .ring { color: inherit; }
.context-trigger[data-unknown] .ring { background: none; mask: none; border: 1px dashed var(--vr-color-text-subtle); box-sizing: border-box; }
.context-details { max-width: min(260px, 70vw); font-size: var(--vr-font-size-sm); }

.bar {
  display: inline-flex;
  width: 36px;
  height: 4px;
  overflow: hidden;
  background: var(--vr-color-border-strong);
  border-radius: var(--vr-radius-full);
}

.ring {
  width: 0.9em;
  aspect-ratio: 1;
  background: conic-gradient(currentColor var(--context-fill), var(--vr-color-border-strong) 0);
  border-radius: 50%;
  mask: radial-gradient(farthest-side, transparent calc(100% - 2px), currentColor 0);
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
