<script setup lang="ts">
import { computed } from 'vue';
import { Handle, Position } from '@vue-flow/core';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { Funnel, SkipForward } from '../../../shared/ui/icons';
import { vTooltip } from '../../../shared/ui/kit';
import { KIND_ICON, STATE_COLOR, STATE_ICON } from '../lib/look';
import { NODE_H, NODE_W, type StepNodeData } from '../lib/layout';
import { useSelectRule } from '../lib/select-scope';
import { useWhen } from '../lib/when';
import RuleStatus from './RuleStatus.vue';

const props = defineProps<{ data: StepNodeData }>();
const { t } = useI18n();
const select = useSelectRule();
const when = useWhen();

const trigger = computed(() => props.data.kind === 'trigger');
const skipped = computed(() => (props.data.skip ? t('rules.skip.line', { time: when(props.data.skip.at), reason: props.data.skip.reason }) : null));
const label = computed(() => {
  const head = trigger.value ? `${t('rules.trigger')} ${props.data.detail}` : `${props.data.kind} ${props.data.detail}`;
  const next = props.data.nextRunAt === null ? '' : `, ${t('rules.nextRun', { time: when(props.data.nextRunAt) })}`;
  return props.data.state ? `${head}${next}, ${t(`rules.state.${props.data.state}`)}` : `${head}${next}`;
});
const tone = computed(() => (props.data.state ? { '--state': STATE_COLOR[props.data.state] } : undefined));
</script>

<template>
  <div
    role="button"
    tabindex="0"
    class="step"
    :style="[{ width: `${NODE_W}px`, height: `${NODE_H}px` }, tone]"
    :data-kind="data.kind"
    :data-state="data.state ?? undefined"
    :data-ring="data.ring || undefined"
    v-tooltip="label"
    :aria-label="label"
    :data-testid="trigger ? 'rule-trigger-node' : 'rule-step-node'"
    :data-path="data.path"
    @click="select(data.ruleKey)"
    @keydown.enter.prevent="select(data.ruleKey)"
    @keydown.space.prevent="select(data.ruleKey)"
  >
    <Handle type="target" :position="Position.Left" class="handle" :connectable="false" />
    <span class="top">
      <component :is="KIND_ICON[data.kind]" :size="11" class="icon" />
      <span class="caption">{{ data.caption }}</span>
      <RuleStatus :badge="data.badge" />
      <span v-if="skipped" v-tooltip="skipped" class="mark skip" role="img" :aria-label="skipped" data-testid="rule-skip-mark"><SkipForward :size="11" /></span>
      <span v-if="data.filtered" v-tooltip="t('rules.filtered')" class="mark"><Funnel :size="11" /></span>
      <component :is="STATE_ICON[data.state]" v-if="data.state" :size="12" :stroke-width="2.2" class="state" />
    </span>
    <span class="detail">{{ data.detail }}</span>
    <Handle type="source" :position="Position.Right" class="handle" :connectable="false" />
  </div>
</template>

<style scoped>
.step {
  position: relative;
  display: flex;
  flex-direction: column;
  justify-content: center;
  gap: 1px;
  padding: 0 var(--vr-space-2);
  border: 1px solid var(--state, var(--vr-color-border-strong));
  border-radius: var(--vr-radius-md);
  background: var(--vr-color-surface-raised);
  color: var(--vr-color-text);
  cursor: pointer;
}

.step[data-kind='trigger'] {
  background: var(--vr-color-surface-muted);
}

.step:hover {
  border-color: var(--state, var(--vr-color-focus));
}

.step:focus-visible {
  outline: 2px solid var(--vr-color-focus);
  outline-offset: 2px;
}

.step[data-state='skipped'],
.step[data-state='not_reached'],
.step[data-state='pending'] {
  border-style: dashed;
}

.step[data-state='not_reached'],
.step[data-state='pending'] {
  opacity: 0.55;
}

.step[data-state='failed'] {
  box-shadow: 0 0 0 3px var(--vr-tint-crashed);
}

.step[data-ring] {
  box-shadow:
    0 0 0 4px var(--vr-tint-feedback),
    0 0 0 1px var(--vr-status-feedback);
  animation: pulse 1s ease-in-out infinite;
}

@keyframes pulse {
  50% {
    box-shadow:
      0 0 0 6px var(--vr-tint-feedback),
      0 0 0 1px var(--vr-status-feedback);
  }
}

@media (prefers-reduced-motion: reduce) {
  .step[data-ring] {
    animation: none;
  }
}

:root.vr-reduce-motion .step[data-ring] {
  animation: none;
}

.top {
  display: flex;
  align-items: center;
  gap: var(--vr-space-1);
  min-width: 0;
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-2xs);
  line-height: 1.3;
}

.icon,
.mark {
  display: inline-flex;
  flex: none;
}

.skip {
  color: var(--vr-status-idle);
}

.caption,
.detail {
  overflow: hidden;
  min-width: 0;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.caption {
  flex: 1;
}

.state {
  flex: none;
  color: var(--state);
}

.detail {
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-note);
  line-height: 1.4;
}

.step[data-state='skipped'] .detail {
  color: var(--vr-color-text-muted);
}

.handle {
  opacity: 0;
  pointer-events: none;
}
</style>
