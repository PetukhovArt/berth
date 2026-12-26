<script setup lang="ts">
import { computed, nextTick, onDeactivated, shallowRef, useTemplateRef, watch } from 'vue';
import { ContextMeter, type ContextFill } from '../../../entities/session';
import { type LimitWindow } from '../../../entities/subscription-limits';
import { useProviders } from '../../../shared/api/providers';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { ChevronRight } from '../../../shared/ui/icons';
import { VButton } from '../../../shared/ui/kit';
import PhoneSheet from '../../../shared/ui/PhoneSheet.vue';
import PickerSubscriptionUsage from './PickerSubscriptionUsage.vue';

const props = defineProps<{
  context: ContextFill | null;
  model: string;
  modelId?: string;
  provider?: string | null;
  limits: readonly LimitWindow[];
  expiredLimits: readonly LimitWindow[];
  remote: boolean;
}>();
const { t, formatNumber } = useI18n();
const providers = useProviders();
const visible = shallowRef(false);
const summary = useTemplateRef<HTMLElement>('summary');
const context = computed(() => {
  const fill = props.context;
  return fill && Number.isFinite(fill.used) && fill.used >= 0 && Number.isFinite(fill.size) && fill.size > 0 ? fill : null;
});
const contextDetail = computed(() => {
  const fill = context.value;
  return fill ? t('agents.context.tooltip', {
    used: formatNumber(fill.used), size: formatNumber(fill.size), percent: Math.min(100, Math.round(fill.used / fill.size * 100)),
  }) : t('chat.quick.contextMissing');
});
const profile = computed(() => {
  const id = props.provider?.replace(/^acp:/, '');
  return providers.value.find(row => row.id === id)?.name || props.provider || '';
});
const normalized = (name: string) => name.toLowerCase().replace(/[^a-z0-9]/g, '');
const modelNames = computed(() => new Set([props.model, props.modelId ?? ''].map(normalized).filter(name => name && name !== 'default')));
const reported = (row: LimitWindow) => row.remainingPercent !== null
  ? Number.isFinite(row.remainingPercent) && row.remainingPercent >= 0 && row.remainingPercent <= 100
  : row.usedUsd != null && Number.isFinite(row.usedUsd) && row.usedUsd >= 0 && (row.limitUsd == null || (Number.isFinite(row.limitUsd) && row.limitUsd > 0));

const modelGroups = computed(() => new Set([...props.limits, ...props.expiredLimits]
  .filter(row => row.models.some(name => modelNames.value.has(normalized(name)))).map(row => row.group)));

function applicable(rows: readonly LimitWindow[]) {
  return rows.filter(row => (row.group == null || modelGroups.value.has(row.group)) && reported(row));
}

const limits = computed(() => props.remote ? [] : applicable(props.limits));
const percentLimits = computed(() => limits.value.filter(row => row.remainingPercent !== null));
const stale = computed(() => !props.remote && applicable(props.expiredLimits).length > 0);
const hasQuota = computed(() => !stale.value && limits.value.length > 0);
const hasSummary = computed(() => Boolean(context.value) || hasQuota.value);
const quotaReason = computed(() => t(props.remote ? 'chat.quick.quotaRemoteReason' : stale.value ? 'chat.quick.quotaExpiredReason' : 'chat.quick.quotaModelUnknown'));

function open() { visible.value = true; }
function returnFocus() {
  void nextTick(() => summary.value?.querySelector<HTMLButtonElement>('button')?.focus({ preventScroll: true }));
}

watch(() => props.provider, () => { visible.value = false; });
onDeactivated(() => { visible.value = false; });
defineExpose({ open });
</script>

<template>
  <div v-if="hasSummary" ref="summary" class="phone-usage">
    <VButton type="button" class="usage-trigger" severity="secondary" text aria-haspopup="dialog"
      :aria-expanded="visible" :title="t('chat.quick.sessionMeters')"
      data-testid="phone-session-usage" @click="open">
      <span v-if="context" class="usage-part">
        {{ t('chat.quick.context') }}
        <ContextMeter :fill="context" compact />
      </span>
      <span v-if="hasQuota" class="usage-part quota-summary">
        <template v-if="percentLimits.length">
          {{ t('chat.quick.quotaLeft') }}
          <PickerSubscriptionUsage :limits="percentLimits" :model-label="model" :summary-size="15" />
        </template>
        <span v-else>{{ t('chat.subscriptionLimits.spend') }}</span>
      </span>
      <ChevronRight :size="16" aria-hidden="true" />
    </VButton>
  </div>
  <PhoneSheet v-model="visible" :label="t('chat.quick.sessionMeters')" :title="t('chat.quick.sessionMeters')" close-testid="phone-session-usage-close" data-testid="phone-session-usage-sheet" @after-hide="returnFocus" @keydown.esc.stop.prevent="visible = false">
    <div class="usage-details">
      <dl v-if="profile || model" class="usage-identity">
        <template v-if="profile"><dt>{{ t('chat.quick.profileIdentity') }}</dt><dd data-testid="phone-usage-profile">{{ profile }}</dd></template>
        <template v-if="model"><dt>{{ t('chat.quick.modelIdentity') }}</dt><dd data-testid="phone-usage-model">{{ model }}</dd></template>
      </dl>
      <section>
        <h3>{{ t('chat.quick.contextUsed') }}</h3>
        <p data-testid="phone-usage-context">{{ contextDetail }}</p>
      </section>
      <section>
        <h3>{{ t('chat.subscriptionLimits.title') }}</h3>
        <PickerSubscriptionUsage v-if="limits.length" :limits="limits" :model-label="model" explicit-amounts />
        <p v-if="!limits.length || stale" data-testid="phone-usage-quota-status">{{ quotaReason }}</p>
      </section>
    </div>
  </PhoneSheet>
</template>

<style scoped>
.phone-usage { min-width: 0; }
.phone-usage .usage-trigger {
  inline-size: 100%;
  block-size: var(--vr-space-8);
  min-block-size: var(--vr-space-8);
  padding-block: 0;
  gap: var(--vr-space-2);
  justify-content: center;
  font-size: var(--vr-font-size-xs);
  white-space: nowrap;
}
.usage-part {
  display: inline-flex;
  align-items: center;
  gap: var(--vr-space-1);
  min-inline-size: 0;
  font-variant-numeric: tabular-nums;
}
.usage-part + .quota-summary {
  border-inline-start: 1px solid var(--vr-color-border);
  padding-inline-start: var(--vr-space-2);
}
.usage-details { display: grid; gap: var(--vr-space-4); overflow-wrap: anywhere; }
.usage-details h3, .usage-details p { margin: 0; }
.usage-details h3 { font-size: var(--vr-font-size-sm); margin-bottom: var(--vr-space-2); }
.usage-identity { display: grid; grid-template-columns: auto minmax(0, 1fr); gap: var(--vr-space-1) var(--vr-space-3); margin: 0; }
.usage-identity dt, .usage-details p { color: var(--vr-color-text-muted); }
.usage-identity dd { margin: 0; min-inline-size: 0; }
</style>
