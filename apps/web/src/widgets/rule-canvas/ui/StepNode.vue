<script setup lang="ts">
import { computed } from 'vue';
import { Handle, Position } from '@vue-flow/core';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { ChevronLeft, ChevronRight, Eye, Funnel, SkipForward, Trash2 } from '../../../shared/ui/icons';
import { vTooltip, VIconButton } from '../../../shared/ui/kit';
import { STATE_COLOR, STATE_ICON, stepIcon } from '../lib/look';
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
  const head = trigger.value ? `${t('rules.trigger')} ${props.data.detail}` : `${props.data.kind} ${props.data.detail}`.trim();
  const readOnly = props.data.editable ? '' : ` (${t('rules.edit.readOnlyBadge')})`;
  const next = props.data.nextRunAt === null ? '' : `, ${t('rules.nextRun', { time: when(props.data.nextRunAt) })}`;
  const problems = props.data.problems ? `, ${t('rules.edit.problems', { count: props.data.problems })}` : '';
  return props.data.state ? `${head}${readOnly}${next}, ${t(`rules.state.${props.data.state}`)}${problems}` : `${head}${readOnly}${next}${problems}`;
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
      :data-readonly="!data.editable || undefined"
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
        <component :is="stepIcon(data.kind)" :size="12" class="icon" />
        <span class="caption">{{ data.caption }}</span>
        <span v-if="!data.editable" v-tooltip="t('rules.edit.readOnlyStep')" class="mark readonly" role="img" :aria-label="t('rules.edit.readOnlyStep')" data-testid="rule-step-readonly"><Eye :size="11" /></span>
        <RuleStatus :badge="data.badge" />
        <span v-if="skipped" v-tooltip="skipped" class="mark skip" role="img" :aria-label="skipped" data-testid="rule-skip-mark"><SkipForward :size="12" /></span>
        <span v-if="data.filtered" v-tooltip="t('rules.filtered')" class="mark"><Funnel :size="12" /></span>
        <component :is="STATE_ICON[data.state]" v-if="data.state" :size="12" :stroke-width="2.2" class="state" />
      </span>
      <span class="detail vr-truncate">{{ data.detail }}</span>
      <Handle type="source" :position="Position.Right" class="handle" :connectable="false" />
    </div>
    <span v-if="data.problems" class="count" aria-hidden="true" data-testid="rule-node-problems">{{ data.problems }}</span>
    <div v-if="data.actions" class="actions" role="toolbar" :aria-label="t('rules.edit.stepActions')" data-testid="rule-step-actions">
      <span v-tooltip="data.actions.earlier === 'readonly' ? t('rules.edit.moveAcrossReadOnly') : undefined" class="action-slot">
        <VIconButton
          :label="data.actions.earlier === 'readonly' ? `${t('rules.edit.earlier')}: ${t('rules.edit.moveAcrossReadOnly')}` : t('rules.edit.earlier')"
          :disabled="data.actions.busy || data.actions.earlier !== 'ok'"
          data-testid="rule-step-earlier"
          @click.stop="actions.move(data.ruleKey, data.path, -1)"
        >
          <template #icon><ChevronLeft :size="14" /></template>
        </VIconButton>
      </span>
      <span v-tooltip="data.actions.later === 'readonly' ? t('rules.edit.moveAcrossReadOnly') : undefined" class="action-slot">
        <VIconButton
          :label="data.actions.later === 'readonly' ? `${t('rules.edit.later')}: ${t('rules.edit.moveAcrossReadOnly')}` : t('rules.edit.later')"
          :disabled="data.actions.busy || data.actions.later !== 'ok'"
          data-testid="rule-step-later"
          @click.stop="actions.move(data.ruleKey, data.path, 1)"
        >
          <template #icon><ChevronRight :size="14" /></template>
        </VIconButton>
      </span>
      <span v-tooltip="!data.actions.deletable ? t('rules.edit.deleteHasReadOnly') : undefined" class="action-slot">
        <VIconButton
          :label="!data.actions.deletable ? `${t('rules.edit.deleteStep')}: ${t('rules.edit.deleteHasReadOnly')}` : t('rules.edit.deleteStep')"
          :disabled="data.actions.busy || !data.actions.deletable"
          severity="danger"
          data-testid="rule-step-delete"
          @click.stop="actions.remove($event.currentTarget as HTMLElement, data.ruleKey, data.path)"
        >
          <template #icon><Trash2 :size="14" /></template>
        </VIconButton>
      </span>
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

.step[data-readonly] {
  background: var(--vr-color-surface-sunken);
}

.action-slot {
  display: inline-flex;
}

.readonly {
  color: var(--vr-color-text-subtle);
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

.caption {
  overflow: hidden;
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
