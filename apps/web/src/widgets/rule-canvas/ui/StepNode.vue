<script setup lang="ts">
import { computed } from 'vue';
import { Handle, Position } from '@vue-flow/core';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { ChevronLeft, ChevronRight, Funnel, SkipForward, Trash2 } from '../../../shared/ui/icons';
import { VButton, vTooltip } from '../../../shared/ui/kit';
import { KIND_ICON, STATE_COLOR, STATE_ICON } from '../lib/look';
import { NODE_H, NODE_W, type StepNodeData } from '../lib/layout';
import { useCanvasActions } from '../lib/select-scope';
import { useWhen } from '../lib/when';
import RuleStatus from './RuleStatus.vue';

const props = defineProps<{ data: StepNodeData }>();
const { t } = useI18n();
const actions = useCanvasActions();
const when = useWhen();
const pick = () => actions.selectNode(props.data.ruleKey, props.data.path);

const trigger = computed(() => props.data.kind === 'trigger');
const skipped = computed(() => (props.data.skip ? t('rules.skip.line', { time: when(props.data.skip.at), reason: props.data.skip.reason }) : null));
const label = computed(() => {
  const head = trigger.value ? `${t('rules.trigger')} ${props.data.detail}` : `${props.data.kind} ${props.data.detail}`;
  const next = props.data.nextRunAt === null ? '' : `, ${t('rules.nextRun', { time: when(props.data.nextRunAt) })}`;
  const problems = props.data.problems ? `, ${t('rules.edit.problems', { count: props.data.problems })}` : '';
  return props.data.state ? `${head}${next}, ${t(`rules.state.${props.data.state}`)}${problems}` : `${head}${next}${problems}`;
});
const tone = computed(() => (props.data.state ? { '--state': STATE_COLOR[props.data.state] } : undefined));
</script>

<template>
  <div class="node" :style="{ width: `${NODE_W}px`, height: `${NODE_H}px` }">
    <div
      role="button"
      tabindex="0"
      class="step"
      :style="tone"
      :data-kind="data.kind"
      :data-state="data.state ?? undefined"
      :data-ring="data.ring || undefined"
      :data-problems="data.problems || undefined"
      :data-selected="data.selected || undefined"
      v-tooltip="label"
      :aria-label="label"
      :aria-pressed="data.selected"
      :data-testid="trigger ? 'rule-trigger-node' : 'rule-step-node'"
      :data-path="data.path"
      @click="pick"
      @keydown.enter.prevent="pick"
      @keydown.space.prevent="pick"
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
    <span v-if="data.problems" class="count" aria-hidden="true" data-testid="rule-node-problems">{{ data.problems }}</span>
    <div v-if="data.actions" class="actions" role="toolbar" :aria-label="t('rules.edit.stepActions')" data-testid="rule-step-actions">
      <VButton v-tooltip="t('rules.edit.earlier')" text severity="secondary" size="small" :aria-label="t('rules.edit.earlier')" :disabled="!data.actions.earlier" data-testid="rule-step-earlier" @click.stop="actions.move(data.ruleKey, data.path, -1)">
        <template #icon><ChevronLeft :size="13" /></template>
      </VButton>
      <VButton v-tooltip="t('rules.edit.later')" text severity="secondary" size="small" :aria-label="t('rules.edit.later')" :disabled="!data.actions.later" data-testid="rule-step-later" @click.stop="actions.move(data.ruleKey, data.path, 1)">
        <template #icon><ChevronRight :size="13" /></template>
      </VButton>
      <VButton v-tooltip="t('rules.edit.deleteStep')" text severity="danger" size="small" :aria-label="t('rules.edit.deleteStep')" data-testid="rule-step-delete" @click.stop="actions.remove($event.currentTarget as HTMLElement, data.ruleKey, data.path)">
        <template #icon><Trash2 :size="13" /></template>
      </VButton>
    </div>
  </div>
</template>

<style scoped>
.node {
  position: relative;
}

.count {
  position: absolute;
  top: -8px;
  right: -8px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  min-width: 1.6em;
  height: 1.6em;
  padding: 0 0.4em;
  border-radius: var(--vr-radius-full);
  background: var(--vr-status-crashed);
  color: var(--vr-color-surface);
  font-size: var(--vr-font-size-key);
  font-weight: 700;
  pointer-events: none;
}

.actions {
  position: absolute;
  bottom: calc(100% + 6px);
  left: 50%;
  z-index: 3;
  display: flex;
  gap: 1px;
  padding: 2px;
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-lg);
  background: var(--vr-color-surface-raised);
  box-shadow: var(--vr-shadow-card);
  transform: translateX(-50%);
}

.step {
  position: relative;
  width: 100%;
  height: 100%;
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

.step[data-selected] {
  box-shadow: 0 0 0 2px var(--vr-color-focus);
}

.step[data-problems] {
  border-color: var(--vr-status-crashed);
  box-shadow: 0 0 0 3px var(--vr-tint-crashed);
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
