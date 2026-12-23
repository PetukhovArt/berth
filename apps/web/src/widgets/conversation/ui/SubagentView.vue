<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, shallowRef, useTemplateRef, watch, type Ref } from 'vue';
import { ChevronLeft } from '../../../shared/ui/icons';
import { VButton, vTooltip } from '../../../shared/ui/kit';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { describeError, deriveSubagents, modelLabel, readSubagentTranscript, subagentSeconds, type Harness, type Subagent, type TranscriptMessage } from '../../../entities/session';
import ChatComposer from './ChatComposer.vue';
import ChatStates from './ChatStates.vue';
import { useChatColumn } from '../model/chatColumn';
import { chatBlocks } from '../model/chatBlocks';
import { chatFocusMode } from '../model/chatFocus';
import { durationLabel } from '../model/duration';
import ChatFeed from './ChatFeed.vue';

const TAIL = 400;
const PIN_PX = 48;
const POLL_MS = 2000;

const props = defineProps<{ harness: Harness; sessionId: string; agent: Subagent; agentLabel: string; root: string | null; panelId?: string; now: number; draftState: Ref<string>; sendMessage?: (text: string) => Promise<void> }>();
const emit = defineEmits<{ close: [] }>();

const { t } = useI18n();
const scroller = useTemplateRef<HTMLElement>('scroller');
const column = useChatColumn(scroller);
const stickToEnd = shallowRef(true);
function trackScroll() {
  const box = scroller.value;
  stickToEnd.value = !box || box.scrollHeight - box.scrollTop - box.clientHeight < PIN_PX;
}
const messages = shallowRef<TranscriptMessage[]>([]);
const loading = shallowRef(true);
const error = shallowRef<string | null>(null);
const missing = shallowRef(false);
const sending = shallowRef(false);
const modelChip = computed(() => [props.agentLabel, props.agent.model ? modelLabel(props.agent.model) : null].filter(Boolean).join(' · '));

async function send(text: string) {
  if (!props.sendMessage || sending.value) return false;
  sending.value = true;
  try {
    await props.sendMessage(text);
    stickToEnd.value = true;
    if (busy) finalRead = true;
    else void load();
    return true;
  } finally {
    sending.value = false;
  }
}

async function noMcp() {}

const ownArrowControls = 'form, input, textarea, select, [contenteditable], [role="combobox"], [role="listbox"], [role="menu"], [role="menubar"], [role="tablist"], [role="slider"], [role="separator"]';
function onKeydown(event: KeyboardEvent) {
  if (event.defaultPrevented || event.isComposing || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  if (event.key !== 'Escape' && (event.key !== 'ArrowLeft' || !(event.target instanceof Element) || event.target.closest(ownArrowControls))) return;
  event.preventDefault();
  event.stopPropagation();
  emit('close');
}

const running = computed(() => props.agent.state === 'running');
const blocks = computed(() => chatBlocks(messages.value, { focusMode: chatFocusMode.value }));
const nested = computed(() => new Map(deriveSubagents(messages.value, running.value).all.map((entry) => [entry.callId, entry])));
const seconds = computed(() => subagentSeconds(props.agent, props.now));
let generation = 0;
let busy = false;
let finalRead = false;
let timer: ReturnType<typeof setInterval> | undefined;

async function load() {
  if (busy) return;
  busy = true;
  const current = generation;
  try {
    const next = await readSubagentTranscript({ harness: props.harness, id: props.sessionId }, props.agent.callId, TAIL);
    if (current !== generation) return;
    missing.value = next === null;
    messages.value = next ?? [];
    error.value = null;
  } catch (e) {
    if (current === generation) error.value = describeError(e);
  } finally {
    busy = false;
    if (current === generation) {
      loading.value = false;
      if (finalRead) {
        finalRead = false;
        void load();
      }
    }
  }
  if (!stickToEnd.value || current !== generation) return;
  await nextTick();
  const box = scroller.value;
  if (box && stickToEnd.value && current === generation) box.scrollTop = box.scrollHeight;
}

watch(
  () => [props.sessionId, props.agent.callId] as const,
  () => {
    loading.value = true;
    void load();
  },
  { immediate: true },
);

watch(
  running,
  (on, was) => {
    clearInterval(timer);
    timer = on ? setInterval(() => void load(), POLL_MS) : undefined;
    if (was && !on) {
      if (busy) finalRead = true;
      else void load();
    }
  },
  { immediate: true },
);

onBeforeUnmount(() => {
  generation += 1;
  clearInterval(timer);
});
</script>

<template>
  <section class="view" data-testid="subagent-view" :data-call-id="agent.callId" :data-state="agent.state" @keydown="onKeydown">
    <header class="head">
      <VButton class="back" :label="t('chat.subagents.back')" text severity="secondary" size="small" data-testid="subagent-view-back" aria-keyshortcuts="ArrowLeft Escape" @click="emit('close')">
        <template #icon><ChevronLeft :size="16" /></template>
      </VButton>
      <div class="title">
        <span v-tooltip="agent.description" class="name vr-truncate" data-testid="subagent-view-title">{{ agent.description }}</span>
        <span class="meta">
          <span>{{ agent.kind ?? t('chat.subagents.noType') }}</span>
          <span v-if="agent.model">{{ modelLabel(agent.model) }}</span>
          <span v-if="seconds !== null" class="time">{{ durationLabel(seconds) }}</span>
          <span data-testid="subagent-view-state">{{ t(`chat.subagents.state.${agent.state}`) }}</span>
        </span>
      </div>
    </header>
    <div class="body" :style="column.style.value">
      <div class="scroll-box">
        <div ref="scroller" class="scroll" data-testid="subagent-view-scroll" @scroll.passive="trackScroll">
          <ChatStates v-if="loading" class="column" state="loading" />
          <ChatStates v-else-if="error" class="column" state="error" :message="error" @retry="load" />
          <p v-else-if="missing" class="column state" :data-testid="running ? 'subagent-view-pending' : 'subagent-view-missing'">{{ running ? t('chat.subagents.transcriptPending') : t('chat.subagents.transcriptMissing') }}</p>
          <ChatStates v-else-if="!messages.length" class="column" state="empty" />
          <ChatFeed v-else class="column" :blocks="blocks" :stick-to-end="stickToEnd" :harness="harness" :agent-label="agentLabel" :root="root" :panel-id="panelId" :subagent-of="nested" :now="now" :subagents-openable="false" />
        </div>
      </div>
      <ChatComposer v-if="sendMessage" :messages="messages" :suggestion="null" :model-chip="modelChip" :sending="sending" :slash-source="null" :stop="null" :send="send" :quotes="[]" :caps="null" :options="[]" :mcp="[]" :refresh-mcp="noMcp" :control-mcp="noMcp" :worktree-id="null" :context="null" :draft-state="draftState" :input-label="t('chat.subagents.message', { name: agent.description })" text-only />
    </div>
  </section>
</template>

<style scoped src="./chat-layout.css"></style>

<style scoped>
.view {
  display: flex;
  flex: 1;
  flex-direction: column;
  min-height: 0;
}

.head {
  display: flex;
  flex: none;
  align-items: center;
  gap: var(--vr-space-2);
  padding: var(--vr-space-1) var(--vr-space-3);
  border-bottom: 1px solid var(--vr-color-border);
}

.back {
  flex: none;
  min-height: var(--vr-size-row);
}

:root[data-vr-viewport='phone'] .head {
  padding-block: 0;
}

:root[data-vr-viewport='phone'] .back {
  min-height: var(--vr-size-control);
  outline-offset: -2px;
}

.title {
  display: flex;
  flex: 1;
  flex-direction: column;
  min-width: 0;
}

.name {
  font-size: var(--vr-font-size-label);
  font-weight: 600;
}

.meta {
  display: flex;
  flex-wrap: wrap;
  gap: 0 var(--vr-space-2);
  font-size: var(--vr-font-size-2xs);
  color: var(--vr-color-text-muted);
}

.time {
  font-variant-numeric: tabular-nums;
}

.state {
  margin-block: 0;
  font-size: var(--vr-font-size-sm);
  color: var(--vr-color-text-muted);
}

</style>
