<script setup lang="ts">
import { computed, nextTick, shallowRef, useTemplateRef } from 'vue';
import { Check, ChevronDown, ChevronRight, ChevronUp, LoaderCircle } from '../../../shared/ui/icons';
import { VMessage, VRowButton, useIsPhone, vTooltip } from '../../../shared/ui/kit';
import { inspectorShown } from '../../../shared/model/inspector';
import { useVirtualRows } from '../../../shared/ui/virtual-rows/useVirtualRows';
import { worktreeOf } from '../../../features/session-view-switch';
import { openLink } from '../../../features/open-link';
import RichContent from '../../../shared/ui/rich-content/RichContent.vue';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { HarnessIcon, modelLabel, type AcpDetailContent, type AcpQueuedPrompt, type Checkpoint, type Subagent } from '../../../entities/session';
import type { ChatBlock } from '../model/chatBlocks';
import type { FeedNote } from '../model/feedNotes';
import type { SessionActivity } from '../model/sessionActivities';
import { durationLabel } from '../model/duration';
import ToolGroup from './ToolGroup.vue';
import TurnFiles from './TurnFiles.vue';
import CheckpointRow from './CheckpointRow.vue';
import SubagentGroup from './SubagentGroup.vue';
import StoredAttachments from './StoredAttachments.vue';
import QueuedBubble from './QueuedBubble.vue';
import RewindAction from './RewindAction.vue';
import HistoryDetail from './HistoryDetail.vue';
import LinkifiedText from './LinkifiedText.vue';

const props = withDefaults(
  defineProps<{
    blocks: readonly ChatBlock[];
    harness: string | null;
    agentLabel: string;
    root: string | null;
    place?: string;
    panelId?: string;
    agentId?: string | null;
    checkpointOf?: ReadonlyMap<string, Checkpoint>;
    rewindOf?: ReadonlyMap<string, { seq: number; files: boolean }>;
    rewind?: (seq: number, text: string) => Promise<void>;
    spoken?: ReadonlySet<string>;
    subagentOf: ReadonlyMap<string, Subagent>;
    activities?: readonly SessionActivity[];
    now: number;
    subagentsOpenable?: boolean;
    found?: string | null;
    findThought?: string | null;
    notes?: readonly FeedNote[];
    workingSince?: number | null;
    queued?: readonly AcpQueuedPrompt[];
    canSendNow?: boolean;
    renderAll?: boolean;
    stickToEnd?: boolean;
    detailText?: (seq: number, id: string) => Promise<AcpDetailContent>;
    detailFocus?: string | null;
  }>(),
  { place: '', panelId: undefined, agentId: null, checkpointOf: () => new Map(), rewindOf: () => new Map(), spoken: () => new Set(), subagentsOpenable: true, found: null, findThought: null, notes: () => [], workingSince: null, queued: () => [] },
);
const emit = defineEmits<{ restored: []; detailReady: [];openSubagent: [callId: string]; editQueued: [id: number, text: string]; removeQueued: [id: number]; sendQueuedNow: [id: number] }>();

const { t, formatDate } = useI18n();
const phone = useIsPhone();
const openLocal = (target: { path: string; hash: string; line?: number; column?: number }) => openLink({ kind: 'local', ...target }, { from: props.panelId });
const inlineFiles = computed(() => phone.value || !inspectorShown.value || !props.panelId || !worktreeOf(props.panelId));
const visibleBlocks = computed(() => inlineFiles.value ? props.blocks : props.blocks.filter((block) => block.type !== 'files'));
const working = computed(() => (props.workingSince === null ? '' : durationLabel(Math.max(0, Math.round((props.now - props.workingSince) / 1000)))));

type FeedRow = ChatBlock
  | { type: 'note'; key: string; note: FeedNote }
  | { type: 'working'; key: string }
  | { type: 'queued'; key: string; prompt: AcpQueuedPrompt };

const rows = computed<readonly FeedRow[]>(() => {
  if (!props.notes.length && !props.queued.length && props.workingSince === null) return visibleBlocks.value;
  const notesAfter = new Map<string, FeedNote[]>();
  for (const note of props.notes) {
    const notes = notesAfter.get(note.afterKey);
    if (notes) notes.push(note);
    else notesAfter.set(note.afterKey, [note]);
  }
  const next: FeedRow[] = [];
  for (const block of visibleBlocks.value) {
    next.push(block);
    for (const note of notesAfter.get(block.key) ?? []) next.push({ type: 'note', key: `note-${note.id}`, note });
  }
  if (props.workingSince !== null) next.push({ type: 'working', key: 'working' });
  for (const prompt of props.queued) next.push({ type: 'queued', key: `queued-${prompt.id}`, prompt });
  return next;
});

function estimate(row: FeedRow): number {
  if (row.type === 'message' && row.message.thought) return 36;
  if (row.type === 'prompt' || row.type === 'message') return 40 + Math.min(Math.ceil(row.message.text.length / 80), 24) * 20;
  if (row.type === 'files') return 35 + row.files.length * 30;
  if (row.type === 'queued') return 70;
  if (row.type === 'subagents' || row.type === 'child-activities' || row.type === 'tools') return 39;
  return 23;
}

const feed = useTemplateRef<HTMLOListElement>('feed');
const focusWithin = shallowRef(false);
const expanded = shallowRef<ReadonlySet<string>>(new Set());
const editingQueued = shallowRef<ReadonlySet<string>>(new Set());
const interactionKey = shallowRef<string>();

function toggleKey(keys: ReadonlySet<string>, key: string, value: boolean) {
  const next = new Set(keys);
  if (value) next.add(key);
  else next.delete(key);
  return next;
}

const isThoughtOpen = (key: string) => expanded.value.has(key) || props.found === key || props.findThought === key || props.detailFocus === key;

function trackInteraction(event: Event) {
  const row = event.target instanceof Element ? event.target.closest<HTMLElement>('[data-feed-key]') : null;
  if (row && feed.value?.contains(row)) interactionKey.value = row.dataset.feedKey;
}

function trackFocusIn(event: FocusEvent) {
  focusWithin.value = !(event.target instanceof HTMLElement && event.target.hasAttribute('data-history-anchor'));
  trackInteraction(event);
}

function trackFocusOut(event: FocusEvent) {
  focusWithin.value = event.relatedTarget instanceof Node && !!feed.value?.contains(event.relatedTarget);
}

const requestedDetail = computed(() => props.detailFocus ? rows.value.find((row) => row.key === props.detailFocus ||
  (row.type === 'tools' && row.calls.some((call) => call.message.key === props.detailFocus)))?.key : undefined);

const GAP = 14;
const { entries, tail, measure, reveal, hold, active, hasSelection } = useVirtualRows({
  root: feed,
  viewport: root => root.parentElement,
  items: rows,
  key: (row) => row.key,
  estimate,
  gap: GAP,
  all: () => !!props.renderAll || focusWithin.value,
  pinned: () => [interactionKey.value, props.found, props.findThought, requestedDetail.value, ...editingQueued.value],
  stickToEnd: () => !!props.stickToEnd && !props.renderAll && !focusWithin.value,
});

async function revealLatest() {
  const last = rows.value.at(-1);
  if (!last || !active.value) return false;
  await reveal(last.key, 'end');
  return true;
}

defineExpose({ reveal, hold, revealLatest, virtualized: active, hasSelection, openTool: (key: string) => { expanded.value = toggleKey(expanded.value, key, true); } });

const isLongThought = (text: string) => text.length >= 500 || (text.match(/\n/g)?.length ?? 0) >= 8;

async function toggleThought(key: string, next: boolean) {
  expanded.value = toggleKey(expanded.value, key, next);
  if (!next) {
    await nextTick();
    feed.value?.querySelector<HTMLElement>(`[data-feed-key="${CSS.escape(key)}"]`)?.scrollIntoView({ block: 'nearest' });
  }
}
</script>

<template>
  <ol ref="feed" class="messages" role="list" :data-virtual="active || undefined" data-testid="conversation-messages" @click.capture="trackInteraction" @focusin="trackFocusIn" @focusout="trackFocusOut">
    <template v-for="{ item: block, index, key, before } in entries" :key="key">
      <li v-if="before > 0" class="spacer" aria-hidden="true" role="presentation" :style="{ height: `${before}px` }" />
      <li
        :ref="(el) => measure(key, el)"
        :class="block.type === 'note' ? 'note' : block.type === 'working' ? 'note working' : block.type === 'queued' ? 'block queued' : 'block'"
        :style="{ marginBottom: index + 1 < rows.length ? `${GAP}px` : undefined }"
        :aria-posinset="active ? index + 1 : undefined"
        :aria-setsize="active ? rows.length : undefined"
        :data-block="block.type"
        :data-feed-key="key"
        :data-key="block.type === 'note' || block.type === 'working' || block.type === 'queued' ? undefined : key"
        :data-found="key === found || undefined"
        :data-testid="block.type === 'note' ? 'conversation-note' : block.type === 'working' ? 'conversation-working' : block.type === 'queued' ? 'conversation-queued' : undefined"
      >
        <div v-if="block.type === 'prompt'" v-tooltip="block.message.at ? formatDate(block.message.at) : undefined" class="message vr-reveal-host" data-role="user" data-testid="conversation-message">
          <StoredAttachments v-if="block.message.attachments" :attachments="block.message.attachments" />
          <RichContent v-if="block.message.shell && block.message.markdown" class="shell" :data-shell="block.message.shell" :markdown="block.message.markdown" />
          <LinkifiedText v-else-if="block.message.text" class="user" :text="block.message.text" :panel-id="panelId" />
          <HistoryDetail v-if="detailText && block.message.acpDetail" :seq="block.message.acpDetail.seq" :id="block.message.acpDetail.id" :load="detailText" :requested="detailFocus === block.key" @ready="emit('detailReady')" />
          <span v-if="spoken.has(block.message.text.trim())" class="spoken" data-testid="conversation-spoken">{{ t('chat.sentByVoice') }}</span>
          <RewindAction v-if="rewind && rewindOf.get(block.message.key)" :seq="rewindOf.get(block.message.key)!.seq" :files="rewindOf.get(block.message.key)!.files" :agent-label="agentLabel" :apply="(seq) => rewind!(seq, block.message.text)" />
          <CheckpointRow v-if="agentId && checkpointOf.get(block.message.key)" :agent-id="agentId" :checkpoint="checkpointOf.get(block.message.key)!" :place="place" :agent-label="agentLabel" @restored="emit('restored')" />
        </div>
        <div v-else-if="block.type === 'turn'" v-tooltip="block.model ? modelLabel(block.model) : undefined" class="turn" data-testid="conversation-turn">
          <HarnessIcon :harness="harness ?? 'acp'" :size="16" aria-hidden="true" />
          <span>{{ agentLabel }}</span>
          <span v-if="block.seconds !== null" class="turn-time">· {{ durationLabel(block.seconds) }}</span>
        </div>
        <ToolGroup v-else-if="block.type === 'tools'" :calls="block.calls" :seconds="block.seconds" :root="root" :open="expanded.has(key)" :detail-text="detailText" :detail-focus="detailFocus" @update:open="expanded = toggleKey(expanded, key, $event)" @detail-ready="emit('detailReady')" />
        <SubagentGroup v-else-if="block.type === 'subagents' || block.type === 'child-activities'" :agents="block.callIds.flatMap((callId) => subagentOf.get(callId) ?? [])" :activities="block.type === 'child-activities' ? activities : undefined" :now="now" :openable="subagentsOpenable" :open="expanded.has(key)" @update:open="expanded = toggleKey(expanded, key, $event)" @open="emit('openSubagent', $event)" />
        <TurnFiles v-else-if="block.type === 'files'" :files="block.files" :root="root" :panel-id="panelId" />
        <template v-else-if="block.type === 'note'">
          <Check :size="14" />
          <span>{{ block.note.text }}</span>
          <code v-if="block.note.code">{{ block.note.code }}</code>
        </template>
        <template v-else-if="block.type === 'working'">
          <LoaderCircle :size="14" class="vr-spin" />
          <span>{{ t('chat.working', { time: working }) }}</span>
        </template>
        <QueuedBubble v-else-if="block.type === 'queued'" :item="block.prompt" :panel-id="panelId" :editing="editingQueued.has(key)" @update:editing="editingQueued = toggleKey(editingQueued, key, $event)" :agent-label="agentLabel" :can-send-now="canSendNow" @edit="(id, text) => emit('editQueued', id, text)" @remove="emit('removeQueued', $event)" @send-now="emit('sendQueuedNow', $event)" />
        <template v-else-if="block.message.diagnostic">
          <VMessage :severity="block.message.diagnostic.kind === 'provider_retry' ? 'warn' : 'error'" :role="block.message.diagnostic.kind === 'provider_retry' ? 'status' : 'alert'" :aria-live="block.message.diagnostic.kind === 'provider_retry' ? 'polite' : 'assertive'" :data-diagnostic="block.message.diagnostic.kind" data-testid="conversation-provider-diagnostic">
            <strong>{{ t(block.message.diagnostic.kind === 'provider_retry' ? 'chat.providerDiagnostic.retry' : 'chat.providerDiagnostic.failed') }}</strong>
            {{ t(`chat.providerDiagnostic.${block.message.diagnostic.code}`) }}
          </VMessage>
          <HistoryDetail v-if="detailText && block.message.acpDetail" :seq="block.message.acpDetail.seq" :id="block.message.acpDetail.id" :load="detailText" :requested="detailFocus === block.key" @ready="emit('detailReady')" />
        </template>
        <div v-else-if="block.message.thought" v-tooltip="block.message.at ? formatDate(block.message.at) : undefined" class="message thought" data-role="assistant" data-thought="true" :data-open="isThoughtOpen(key) || undefined" data-testid="conversation-message">
          <VRowButton v-tooltip="t('workbench.thoughts.expand')" class="thought-head vr-touch-target" :aria-expanded="isThoughtOpen(key)" data-testid="chat-thought-toggle" @click="toggleThought(key, !isThoughtOpen(key))">
            <template #leading>
              <ChevronDown v-if="isThoughtOpen(key)" :size="12" />
              <ChevronRight v-else :size="12" />
            </template>
            <span>{{ t('workbench.thoughts.label') }}</span>
          </VRowButton>
          <div v-if="isThoughtOpen(key)" class="thought-body" data-testid="chat-thought-body">
            <RichContent class="assistant" :markdown="block.message.text" :base-path="root ?? undefined" :local-opener="openLocal" local-links streaming />
            <HistoryDetail v-if="detailText && block.message.acpDetail" :seq="block.message.acpDetail.seq" :id="block.message.acpDetail.id" :load="detailText" :requested="detailFocus === block.key" @ready="emit('detailReady')" />
          </div>
          <VRowButton v-if="isThoughtOpen(key) && isLongThought(block.message.text)" class="thought-foot" data-testid="chat-thought-collapse" @click="toggleThought(key, false)">
            <template #leading>
              <ChevronUp :size="12" />
            </template>
            <span>{{ t('workbench.thoughts.collapse') }}</span>
          </VRowButton>
        </div>
        <div v-else v-tooltip="block.message.at ? formatDate(block.message.at) : undefined" class="message" :data-role="block.message.role" data-testid="conversation-message">
          <RichContent v-if="block.message.shell && block.message.markdown" class="shell" :data-shell="block.message.shell" :markdown="block.message.markdown" />
          <LinkifiedText v-else-if="block.message.role === 'user'" class="user" :text="block.message.text" :panel-id="panelId" />
          <RichContent v-else class="assistant" :markdown="block.message.text" :base-path="root ?? undefined" :local-opener="openLocal" local-links streaming />
          <HistoryDetail v-if="detailText && block.message.acpDetail" :seq="block.message.acpDetail.seq" :id="block.message.acpDetail.id" :load="detailText" :requested="detailFocus === block.key" @ready="emit('detailReady')" />
        </div>
      </li>
    </template>
    <li v-if="tail > 0" class="spacer" aria-hidden="true" role="presentation" :style="{ height: `${tail}px` }" />
  </ol>
</template>

<style scoped>
.messages {
  display: flex;
  flex-direction: column;
  margin-top: 0;
  margin-bottom: 0;
  padding: 0;
  list-style: none;
  overflow-anchor: none;
}

.spacer {
  flex: none;
  pointer-events: none;
}

.messages :deep(.rich-content .body :is(p, ul, ol, dl, blockquote, h1, h2, h3, h4, h5, h6)) {
  max-width: none;
}

.block {
  line-height: 1.57;
}

.block:focus-visible {
  outline: 2px solid var(--vr-color-accent);
  outline-offset: 2px;
}

.block[data-block='prompt'] {
  display: flex;
  flex-direction: column;
  align-items: flex-end;
  align-self: flex-end;
  max-width: 78%;
}

.block.queued {
  align-self: flex-end;
  max-width: 78%;
}

:root[data-vr-viewport='phone'] .block:is([data-block='prompt'], .queued) {
  max-width: 88%;
}

:root[data-vr-viewport='phone'] .block {
  min-width: 0;
  overflow-wrap: anywhere;
}

.block[data-block='turn'] {
  padding-top: var(--vr-space-1);
}

.message[data-role='user'] {
  display: flex;
  flex-direction: column;
  align-items: flex-end;
}

:root[data-vr-viewport='phone'] .message[data-role='user']:has(> .rewind) {
  display: grid;
  grid-template-columns: var(--vr-size-touch) minmax(0, 1fr);
  justify-items: end;
  max-width: 100%;
  overflow: clip;
}

:root[data-vr-viewport='phone'] .message[data-role='user']:has(> .rewind) > * {
  grid-column: 2;
}

:root[data-vr-viewport='phone'] .message[data-role='user']:has(> .rewind) > .rewind {
  grid-area: 1 / 1;
  align-self: start;
}

.block > .message {
  border-radius: var(--vr-radius-lg);
  transition:
    background-color var(--vr-motion-slow) var(--vr-motion-ease-standard),
    box-shadow var(--vr-motion-slow) var(--vr-motion-ease-standard);
}

.block[data-found] > .message {
  background-color: var(--vr-color-match-bg);
  box-shadow: 0 0 0 var(--vr-space-1) var(--vr-color-match-bg);
}

.spoken {
  font-size: var(--vr-font-size-2xs);
  color: var(--vr-theme-subtle-text, var(--vr-color-text-subtle));
}

.turn {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  font-size: var(--vr-font-size-xs);
  color: var(--vr-theme-muted-text, var(--vr-color-text-muted));
}

.turn-time {
  color: var(--vr-theme-subtle-text, var(--vr-color-text-subtle));
}

.user {
  margin: 0;
  padding: 9px 14px;
  font-size: var(--vr-font-size-sm);
  line-height: 1.57;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  background: var(--vr-theme-message-bg, var(--vr-color-surface-muted));
  color: var(--vr-theme-message-text, var(--vr-theme-chat-text, var(--vr-color-text)));
  border-radius: var(--vr-radius-bubble) var(--vr-radius-bubble) var(--vr-radius-chip) var(--vr-radius-bubble);
}

:root[data-vr-viewport='phone']:not([data-custom-palette]) .user {
  background: linear-gradient(135deg, var(--vr-mobile-bubble-user-start) 0%, var(--vr-mobile-bubble-user-mid) 65%, var(--vr-mobile-bubble-user-end) 100%);
  color: var(--vr-mobile-bubble-user-ink);
  box-shadow: var(--vr-mobile-shadow-bubble-user);
  --rc-chat-link: var(--vr-mobile-bubble-user-ink);
  --rc-chat-link-decoration: underline;
}

.shell {
  font-size: var(--vr-font-size-xs);
}

.shell[data-shell='output'] {
  color: var(--vr-color-text-muted);
}

.assistant {
  --rc-chat-text: var(--vr-theme-assistant-text, var(--vr-theme-chat-text));
  font-size: var(--vr-font-size-sm);
  line-height: 1.57;
  text-wrap: pretty;
}

.message[data-thought] {
  overflow: clip;
  background: var(--vr-color-surface);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-lg);
  color: var(--vr-color-text-muted);
}

.thought-head,
.thought-foot {
  gap: var(--vr-space-2);
  min-height: max(32px, var(--vr-row-min));
  padding-block: 0;
  padding-inline: var(--vr-space-3);
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
  border-radius: 0;
}

.message[data-thought][data-open] > .thought-head {
  position: sticky;
  top: 0;
  z-index: 2;
  background: var(--vr-color-surface);
  border-bottom: 1px solid var(--vr-color-border);
}

.thought-foot {
  border-top: 1px solid var(--vr-color-border);
}

.thought-body {
  padding: var(--vr-space-2) var(--vr-space-3);
  --rc-chat-text: var(--vr-color-text-muted);
}

.thought-body :deep(.rich-content .body blockquote) {
  margin: 0;
  padding-inline-start: 0;
  border-inline-start: 0;
  color: var(--vr-color-text-muted);
}

.thought-body :deep(.assistant) {
  font-size: var(--vr-font-size-xs);
}

.note {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  min-width: 0;
  font-size: var(--vr-font-size-control);
  color: var(--vr-theme-muted-text, var(--vr-color-text-muted));
}

.note code {
  min-width: 0;
  overflow: hidden;
  font-family: var(--vr-font-mono);
  white-space: nowrap;
  text-overflow: ellipsis;
}

.working :deep(svg) {
  color: var(--vr-theme-success, var(--vr-status-running));
}
</style>
