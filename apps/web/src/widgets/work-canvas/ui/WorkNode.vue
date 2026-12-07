<script setup lang="ts">
import { computed } from 'vue';
import { Handle, Position } from '@vue-flow/core';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { vTooltip } from '../../../shared/ui/kit';
import { NODE_H, NODE_W, TURN_COLOR, type WorkNodeData } from '../lib/layout';

const props = defineProps<{ data: WorkNodeData }>();
const emit = defineEmits<{ open: [] }>();
const { t } = useI18n();

const label = computed(() => (props.data.kind === 'mr' ? props.data.mr.label : props.data.issue.key).replace(/^.*\//, ''));
const title = computed(() => (props.data.kind === 'mr' ? props.data.mr.title : props.data.issue.title));
const status = computed(() => {
  const turn = props.data.turn ? t(`work.turn.${props.data.turn}`) : null;
  if (props.data.kind === 'mr') return turn;
  const state = props.data.issue.state ? t('work.state', { state: props.data.issue.state }) : null;
  return [state, turn].filter(Boolean).join(' · ');
});
const tone = computed(() => (props.data.turn ? { '--turn': TURN_COLOR[props.data.turn] } : undefined));
const aria = computed(() => [label.value, title.value, status.value].filter(Boolean).join(', '));
</script>

<template>
  <div
    role="button"
    tabindex="0"
    class="work-node"
    :style="[{ width: `${NODE_W}px`, height: `${NODE_H}px` }, tone]"
    :data-kind="data.kind"
    :data-turn="data.turn ?? undefined"
    :aria-label="aria"
    v-tooltip="title"
    :data-testid="`work-node-${data.kind}`"
    :data-key="data.kind === 'mr' ? data.mr.key : data.issue.key"
    @click="emit('open')"
    @keydown.enter.prevent="emit('open')"
    @keydown.space.prevent="emit('open')"
  >
    <Handle type="target" :position="Position.Left" class="handle" :connectable="false" />
    <span class="key">{{ label }}<template v-if="data.kind === 'epic'"> · {{ t('work.epic') }}</template></span>
    <span class="title">{{ title }}</span>
    <span v-if="status" class="status"><span v-if="data.turn" class="dot" aria-hidden="true" />{{ status }}</span>
    <Handle type="source" :position="Position.Right" class="handle" :connectable="false" />
  </div>
</template>

<style scoped>
.work-node {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 6px 10px;
  overflow: hidden;
  border: 1px solid var(--turn, var(--vr-color-border-strong));
  border-radius: var(--vr-radius-md, 8px);
  background: var(--vr-color-surface-raised);
  color: var(--vr-color-text);
  text-align: left;
  cursor: pointer;
}

.work-node[data-kind='epic'] {
  border-style: dashed;
}

.work-node:hover {
  background: var(--vr-color-surface-muted);
}

.work-node:focus-visible {
  outline: 2px solid var(--vr-color-focus);
  outline-offset: 2px;
}

.key {
  color: var(--vr-color-text-subtle);
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-xs);
}

.title {
  overflow: hidden;
  font-size: var(--vr-font-size-sm);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.status {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  color: var(--turn, var(--vr-color-text-subtle));
  font-size: var(--vr-font-size-xs);
}

.dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
  background: var(--turn);
}

.handle {
  opacity: 0;
}
</style>
