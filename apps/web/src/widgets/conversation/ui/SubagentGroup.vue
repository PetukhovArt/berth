<script setup lang="ts">
import { computed, nextTick, shallowRef, useTemplateRef, watch } from 'vue';
import { Bot, ChevronDown, ChevronRight, ChevronUp, SquareTerminal } from '../../../shared/ui/icons';
import { VRowButton, vTooltip } from '../../../shared/ui/kit';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { subagentCounts, subagentsSeconds, type Subagent, type SubagentState } from '../../../entities/session';
import { durationLabel } from '../model/duration';
import type { SessionActivity } from '../model/sessionActivities';
import SubagentRow from './SubagentRow.vue';

const props = defineProps<{ agents: readonly Subagent[]; now: number; openable: boolean; sheet?: boolean; activities?: readonly SessionActivity[] }>();
const emit = defineEmits<{ open: [callId: string] }>();

const { t } = useI18n();
const open = defineModel<boolean>('open', { default: false });
const groupEl = useTemplateRef<HTMLElement>('group');
const rowsEl = useTemplateRef<HTMLElement>('rows');
const tall = shallowRef(false);

watch(rowsEl, (element, _, onCleanup) => {
  if (!element || props.sheet) {
    tall.value = false;
    return;
  }
  const measure = () => {
    tall.value = element.scrollHeight >= 280;
  };
  measure();
  const observer = new ResizeObserver(measure);
  observer.observe(element);
  onCleanup(() => observer.disconnect());
}, { flush: 'post' });

async function toggleOpen(next: boolean) {
  open.value = next;
  if (!next) {
    await nextTick();
    groupEl.value?.scrollIntoView({ block: 'nearest' });
  }
}
const activityRows = computed(() => props.activities ?? []);
const kindLabel = (activity: SessionActivity) => t(`chat.childActivities.kind.${activity.kind}`);
const stateLabel = (activity: SessionActivity) => t(`chat.childActivities.state.${activity.state}`);
const STATES: readonly SubagentState[] = ['running', 'done', 'failed', 'stopped'];
const LABELS: Record<SubagentState, (count: number) => string> = {
  running: (count) => t('chat.subagents.running', { count }),
  done: (count) => t('chat.subagents.done', { count }),
  failed: (count) => t('chat.subagents.failed', { count }),
  stopped: (count) => t('chat.subagents.stopped', { count }),
};
const chips = computed(() => {
  const counts = subagentCounts(props.agents);
  counts.running += activityRows.value.length;
  return STATES.filter((state) => counts[state] > 0).map((state) => ({ state, count: counts[state] }));
});
const seconds = computed(() => subagentsSeconds(props.agents, props.now));
</script>

<template>
  <div ref="group" class="group" :data-open="open" data-testid="subagent-group">
    <VRowButton v-if="!sheet" v-tooltip="t(activityRows.length ? 'chat.childActivities.toggle' : 'chat.subagents.expand')" class="head" :aria-expanded="open" data-testid="subagent-group-toggle" @click="toggleOpen(!open)">
      <template #leading>
        <ChevronDown v-if="open" :size="12" />
        <ChevronRight v-else :size="12" />
      </template>
      <span class="body">
        <Bot v-if="agents.length" :size="13" class="bot" />
        <SquareTerminal v-else :size="13" class="bot" />
        <span class="summary" data-testid="subagent-group-summary">{{ activityRows.length ? t('chat.childActivities.group', { count: activityRows.length + agents.length }) : t('chat.subagents.group', { count: agents.length }) }}</span>
        <span class="chips">
          <span v-for="chip in chips" :key="chip.state" class="chip" :data-state="chip.state" data-testid="subagent-group-chip">
            <span class="dot" aria-hidden="true" />
            {{ LABELS[chip.state](chip.count) }}
          </span>
        </span>
      </span>
      <template v-if="seconds !== null" #trailing>
        <span class="time" data-testid="subagent-group-time">{{ durationLabel(seconds) }}</span>
      </template>
    </VRowButton>
    <div v-if="sheet || open" ref="rows" class="rows" data-testid="subagent-group-rows">
      <p v-if="agents.length && activityRows.length" class="part" data-testid="child-activities-agents">{{ t('chat.childActivities.subagents') }}</p>
      <ul v-if="agents.length" class="list">
        <li v-for="agent in agents" :key="agent.callId" class="item">
          <SubagentRow class="agent-row" :agent="agent" :now="now" :openable="openable" @open="emit('open', $event)" />
        </li>
      </ul>
      <p v-if="agents.length && activityRows.length" class="part" data-testid="child-activities-other">{{ t('chat.childActivities.other') }}</p>
      <ul v-if="activityRows.length" class="list" data-testid="child-activities-list">
        <li v-for="activity in activityRows" :key="activity.key" class="item activity-row" :data-kind="activity.kind" data-testid="child-activity">
          <SquareTerminal :size="14" class="activity-icon" aria-hidden="true" />
          <span>
            <span class="activity-title">{{ activity.title || kindLabel(activity) }}</span>
            <span class="activity-meta">{{ kindLabel(activity) }}<span v-if="activity.detail"> · {{ activity.detail }}</span></span>
          </span>
          <span class="activity-status">
            <span class="activity-state" :data-state="activity.state">{{ stateLabel(activity) }}</span>
          </span>
        </li>
      </ul>
    </div>
    <VRowButton v-if="!sheet && open && tall" class="collapse-foot" data-testid="subagent-group-collapse" @click="toggleOpen(false)">
      <template #leading>
        <ChevronUp :size="12" />
      </template>
      <span>{{ t('chat.tools.collapse') }}</span>
    </VRowButton>
  </div>
</template>

<style scoped>
.group {
  --inner-radius: calc(var(--vr-radius-lg) - 1px);
  overflow: clip;
  background: var(--vr-color-surface);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-lg);
}

.group :is(.head, .agent-row, .collapse-foot) {
  outline-offset: -2px;
}

.head,
.collapse-foot {
  gap: var(--vr-space-2);
  min-height: max(36px, var(--vr-row-min));
  padding-inline: var(--vr-space-3);
  color: var(--vr-color-text-muted);
  border-radius: var(--inner-radius) var(--inner-radius) 0 0;
}

.group[data-open='true'] > .head {
  position: sticky;
  top: 0;
  z-index: 2;
  background: var(--vr-color-surface);
  border-bottom: 1px solid var(--vr-color-border);
}

.collapse-foot {
  border-radius: 0 0 var(--inner-radius) var(--inner-radius);
  border-top: 1px solid var(--vr-color-border);
  font-size: var(--vr-font-size-xs);
}

.group[data-open='false'] .head,
.list:last-child > .item:last-child > .agent-row {
  border-end-start-radius: var(--inner-radius);
  border-end-end-radius: var(--inner-radius);
}

.body {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  min-width: 0;
}

.bot {
  flex: none;
}

.summary {
  flex: none;
}

.chips {
  display: flex;
  flex: 1;
  flex-wrap: wrap;
  gap: var(--vr-space-1) var(--vr-space-2);
  min-width: 0;
}

.chip {
  display: inline-flex;
  align-items: center;
  gap: var(--vr-space-1);
  padding: 0 var(--vr-space-2);
  font-size: var(--vr-font-size-2xs);
  line-height: 1.8;
  white-space: nowrap;
  background: var(--vr-color-chip-bg);
  border-radius: var(--vr-radius-full);
}

.dot {
  width: 0.5em;
  height: 0.5em;
  background: var(--vr-color-text-subtle);
  border-radius: 50%;
}

.chip[data-state='running'] .dot {
  background: var(--vr-status-running);
}

.chip[data-state='done'] .dot {
  background: var(--vr-status-live);
}

.chip[data-state='failed'] .dot {
  background: var(--vr-status-crashed);
}

.time {
  font-size: var(--vr-font-size-xs);
  white-space: nowrap;
}

.list {
  margin: 0;
  padding: 0;
  list-style: none;
}

.part {
  margin: 0;
  padding: var(--vr-space-2) var(--vr-space-3);
  border-top: 1px solid var(--vr-color-border);
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-2xs);
}

.activity-row {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr) auto;
  align-items: center;
  min-height: var(--vr-size-row);
  gap: var(--vr-space-2);
  padding: var(--vr-space-1) var(--vr-space-3);
  font-size: var(--vr-font-size-label);
  overflow-wrap: anywhere;
}

.activity-title,
.activity-meta {
  display: block;
}

.activity-icon,
.activity-meta,
.activity-state {
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-2xs);
}

.activity-status {
  display: flex;
  flex-direction: column;
  align-items: flex-end;
}

.activity-state[data-state='failed'] {
  color: var(--vr-color-danger);
}

.activity-state[data-state='running'] {
  color: var(--vr-status-running);
}

.item:not(:first-child) {
  border-top: 1px solid var(--vr-color-border);
}
</style>
