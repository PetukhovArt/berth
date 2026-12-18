<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, shallowRef, useTemplateRef, watch } from 'vue';
import type { DockviewPanelApi } from 'dockview-vue';
import { Check, Copy, FolderOpen, GitBranch, Play, SquareTerminal, TriangleAlert } from '../../../shared/ui/icons';
import { VButton, VMessage, VTag, vTooltip } from '../../../shared/ui/kit';
import { copyText } from '../../../shared/lib/atlassian';
import { acpRewind, AGENT_KIND_LABEL, clearHandoff, clearMessageFocus, messageFocusOf, continueInBerth, handoffOf, externalKey, externalOrigin, isChat, externalTarget, checkpointsByPrompt, listCheckpoints, modelLabel, readTranscript, resumeCommand, useExternalSessions, type AcpMcpAction, type Checkpoint, type Harness, type TranscriptMessage, describeError, useBerth, useAction, useSessionDock, derivePhases, derivePlan, PlanStrip, deriveSubagents, stripVisible, sendInput, useFeedbackRequest, sessionKey, cancelAcpTurn, useChat, useContextFill, holdRestored, restoredCount, takeRestored, useSessionStates, consumePromptQuotes, promptQuotesOf, removePromptQuote, editQueuedPrompt, queuePrompt, queuedPromptsOf, removeQueuedPrompt, sendQueuedPromptNow, type AcpAttachmentUpload, type SessionRef, type SlashSource } from '../../../entities/session';
import { inboxChatReturn, useInboxChatContext } from '../../../features/attention';
import { showViewInActivePanel, worktreeOf } from '../../../features/session-view-switch';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { useSettings } from '../../../shared/config/settings/store';
import { agentLogFor } from '../../../shared/model/agentLog';
import { useDock } from '../../../shared/model/dock';
import { view } from '../../../shared/model/nav';
import { chatBlocks } from '../model/chatBlocks';
import { forwardSlashes } from '../../../shared/lib/homePath';
import { COLUMN_EDGES, COLUMN_GUTTER, useChatColumn, type ColumnEdge } from '../model/chatColumn';
import { useClock } from '../model/clock';
import { chatFontScale, zoomChat } from '../model/chatZoom';
import type { FeedNote } from '../model/feedNotes';
import { useChatFind } from '../model/useChatFind';
import ChatFeed from './ChatFeed.vue';
import ChatFindBar from './ChatFindBar.vue';
import ChatStates from './ChatStates.vue';
import FeedbackCard from './FeedbackCard.vue';
import ChatComposer from './ChatComposer.vue';
import SubagentStrip from './SubagentStrip.vue';
import SubagentView from './SubagentView.vue';
import JumpToLatest from '../../../shared/ui/jump-to-latest/JumpToLatest.vue';
import { useJumpToLatest } from '../../../shared/ui/jump-to-latest/useJumpToLatest';

const TAIL = 200;
const PIN_PX = 48;
const COPIED_MS = 1500;
const FOUND_MS = 1600;

const props = defineProps<{ harness: Harness | 'acp'; sessionId: string; terminal?: SessionRef; panelId?: string; panel?: DockviewPanelApi }>();

const { t, formatRelative, formatDate } = useI18n();
const external = useExternalSessions();
const berth = useBerth();
const dock = useSessionDock();
const { shown: shownPanels } = useDock();
const action = useAction();
const scroller = useTemplateRef<HTMLElement>('scroller');
const feed = useTemplateRef<InstanceType<typeof ChatFeed>>('feed');
const column = useChatColumn(scroller);
const latest = useJumpToLatest(scroller, PIN_PX);
const jumpingToLatest = shallowRef(false);

function edgeX(edge: ColumnEdge): number {
  const box = column.box.value;
  if (!box) return 0;
  return edge === 'left' ? box.left : box.left + box.width;
}

function handleX(edge: ColumnEdge): number {
  return COLUMN_GUTTER + edgeX(edge) + (edge === 'left' ? -COLUMN_GUTTER : COLUMN_GUTTER) / 2;
}

function onWheel(event: WheelEvent) {
  if (!event.ctrlKey || event.deltaY === 0) return;
  event.preventDefault();
  zoomChat(event.deltaY < 0 ? 1 : -1);
}
const acp = props.harness === 'acp' ? useChat(props.sessionId) : null;
const harness = computed<Harness | null>(() => (props.harness === 'acp' ? null : props.harness));
const transcript = shallowRef<TranscriptMessage[]>([]);
const panelVisible = shallowRef(props.panel?.isVisible ?? true);
const liveMessages = computed(() => acp?.messages.value ?? transcript.value);
const messages = computed<TranscriptMessage[]>((previous) => !panelVisible.value && previous ? previous : liveMessages.value);
const loadingTranscript = shallowRef(!acp);
const loading = computed(() => acp?.loading.value ?? loadingTranscript.value);
const error = shallowRef<string | null>(null);
const shownError = computed(() => error.value ?? acp?.error.value ?? null);
const copied = shallowRef(false);
const request = props.terminal ? useFeedbackRequest(props.terminal) : null;
const sending = shallowRef(false);
const plan = computed(() => acp?.plan.value ?? derivePlan(messages.value));
const phases = computed(() => derivePhases(messages.value));
const todos = computed(() => {
  const named = new Set(phases.value.map((phase) => phase.text));
  return plan.value.filter((item) => !named.has(item.text));
});
const checkpoints = shallowRef<Checkpoint[]>([]);
const spoken = shallowRef<ReadonlySet<string>>(new Set());
const focus = messageFocusOf(props.harness, props.sessionId);
const reach = shallowRef<string | null>(null);
const reached = shallowRef<string | null>(null);
const seeking = shallowRef<string | null>(null);
let seekWords: readonly string[] = [];
const found = shallowRef<string | null>(null);
let foundTimer: ReturnType<typeof setTimeout> | undefined;

let generation = 0;
let copiedTimer: ReturnType<typeof setTimeout> | undefined;

const session = computed(() => (harness.value ? external?.anyByKey.value.get(externalKey({ harness: harness.value, id: props.sessionId })) : undefined));
const target = computed(() => (session.value ? externalTarget(session.value, berth?.entities.value) : null));
const running = computed(() => session.value?.running ?? false);
const agentId = computed(() => (props.terminal && 'Agent' in props.terminal ? props.terminal.Agent : null));
const agent = computed(() => (agentId.value ? berth?.entities.value.agents.get(agentId.value) : undefined));
const retiredGemini = computed(() => Boolean(acp && agent.value?.acp_provider === 'gemini'));
const states = useSessionStates();
const sessionState = computed(() => (props.terminal ? states.value.get(sessionKey(props.terminal)) : undefined));
const terminalContext = useContextFill(() => (!acp && props.terminal && 'Agent' in props.terminal ? sessionKey(props.terminal) : null));
const context = computed(() => acp?.session.value?.context ?? terminalContext.value);
const quotes = computed(() => (props.terminal ? promptQuotesOf(props.terminal) : []));
const turnRunning = computed(() => sessionState.value?.status === 'running');
const queued = computed(() => (acp ? (acp.session.value?.queue ?? []) : agentId.value ? queuedPromptsOf(agentId.value) : []));
const canSendNow = computed(() => (acp ? (acp.session.value?.caps.steer ?? false) : true));
const live = computed(() => (sessionState.value ? sessionState.value.alive && (sessionState.value.status === 'running' || sessionState.value.status === 'needs_feedback') : running.value));
const settings = useSettings();
const suggestion = computed(() => (agent.value?.status === 'finished' && settings.values.value['daemon.suggestedPrompts'] === true ? (agent.value.suggested_prompt ?? null) : null));
const command = computed(() => (harness.value ? resumeCommand({ harness: harness.value, id: props.sessionId }) : ''));
const handoff = computed(() => (session.value ? handoffOf(session.value) : undefined));
const continueError = computed(() => action.error.value ?? (handoff.value?.state === 'failed' ? handoff.value.message : null));
const canContinue = computed(() => !!session.value && !!target.value && !running.value && !action.busy.value && handoff.value?.state !== 'pending');

const root = computed(() => {
  const own = agent.value ? berth?.entities.value.worktrees.get(agent.value.worktree_id)?.path : undefined;
  return own ?? (props.panelId ? worktreeOf(props.panelId)?.path : undefined) ?? session.value?.cwd ?? null;
});
const agentLabel = computed(() => {
  const own = agent.value;
  if (own) {
    const provider = isChat(own) ? own.acp_provider : null;
    if (!provider) return AGENT_KIND_LABEL[own.kind];
    return Object.entries(AGENT_KIND_LABEL).find(([kind]) => kind === provider)?.[1] ?? provider;
  }
  return harness.value ? t(`workbench.external.harness.${harness.value}`) : AGENT_KIND_LABEL.acp;
});
const feedHarness = computed(() => agent.value?.acp_provider ?? agent.value?.kind ?? harness.value);
const blocks = computed(() => chatBlocks(messages.value));
const promptCount = computed(() => blocks.value.filter((block) => block.type === 'prompt').length);
const roster = computed(() => deriveSubagents(messages.value, live.value));
const subagentOf = computed(() => new Map(roster.value.all.map((agent) => [agent.callId, agent])));
const now = useClock((at) => turnRunning.value || stripVisible(roster.value.current, at));
const workingSince = computed(() => (turnRunning.value ? (sessionState.value?.since ?? null) : null));
const place = computed(() => {
  const entities = berth?.entities.value;
  const worktree = agent.value ? entities?.worktrees.get(agent.value.worktree_id) : undefined;
  const project = worktree ? entities?.projects.get(worktree.project_id) : undefined;
  return [project?.name, worktree?.branch].filter(Boolean).join(' › ');
});
const notes = shallowRef<FeedNote[]>([]);
let noteId = 0;
const find = useChatFind(scroller, () => blocks.value);
const findBar = useTemplateRef<InstanceType<typeof ChatFindBar>>('findBar');
const stripAgents = computed(() => (stripVisible(roster.value.current, now.value) ? roster.value.current : []));
const openedCall = shallowRef<string | null>(null);
const opened = computed(() => (openedCall.value ? subagentOf.value.get(openedCall.value) : undefined));
let savedSubagentReading: ReturnType<typeof chatReading> | undefined;
const checkpointOf = computed(() => new Map([...checkpointsByPrompt(messages.value, checkpoints.value)].filter(([, checkpoint]) => checkpoint.changed)));
const composer = useTemplateRef<InstanceType<typeof ChatComposer>>('composer');
watch([composer, quotes], ([input, next], [previousInput, previous]) => {
  if (input && next.length && (input !== previousInput || next.some((quote) => !previous.includes(quote)))) input.focus();
}, { flush: 'post' });
async function rewindTo(seq: number, text: string) {
  await acpRewind(props.sessionId, seq);
  holdRestored(props.sessionId, [text]);
}
const heldCount = computed(() => (acp && agent.value && isChat(agent.value) ? restoredCount(props.sessionId) : 0));
function drainRestored() {
  if (composer.value && heldCount.value) composer.value.restore(takeRestored(props.sessionId));
}
watch(heldCount, drainRestored, { flush: 'post' });
const rewindOf = computed(() => (acp?.session.value?.caps.rewind && !turnRunning.value ? acp.rewinds.value : undefined));
const slashSource = computed<SlashSource | null>(() => {
  if (acp) {
    const provider = agent.value?.acp_provider ?? agent.value?.kind ?? null;
    const activeHarness: Harness | null = provider === 'claude' || provider === 'codex' || provider === 'grok' || provider === 'antigravity' ? provider : harness.value;
    return { acpAgent: props.sessionId, harness: activeHarness, cwd: root.value };
  }
  return harness.value && root.value ? { harness: harness.value, cwd: root.value } : null;
});
const latestModel = computed(() => {
  for (let i = blocks.value.length - 1; i >= 0; i--) {
    const block = blocks.value[i]!;
    if (block.type === 'turn' && block.model) return block.model;
  }
  return agent.value?.model ?? null;
});
const modelChip = computed(() => [agentLabel.value, latestModel.value ? modelLabel(latestModel.value) : null].filter(Boolean).join(' · '));

async function loadCheckpoints() {
  const id = agentId.value;
  if (!id) {
    checkpoints.value = [];
    return;
  }
  try {
    const next = await listCheckpoints(id);
    if (agentId.value === id) checkpoints.value = next;
  } catch {
    if (agentId.value === id) checkpoints.value = [];
  }
}

watch([agentId, promptCount, turnRunning], () => void loadCheckpoints(), { immediate: true });

async function load() {
  const own = harness.value;
  if (!own) return;
  const current = ++generation;
  const asked = reach.value;
  let pinned = false;
  try {
    const next = await readTranscript({ harness: own, id: props.sessionId }, TAIL, asked);
    if (current !== generation) return;
    const el = scroller.value;
    pinned = !el || el.scrollHeight - el.scrollTop - el.clientHeight < PIN_PX;
    transcript.value = next;
    error.value = null;
  } catch (e) {
    if (current === generation) error.value = describeError(e);
  } finally {
    if (current === generation) {
      loadingTranscript.value = false;
      reached.value = asked;
    }
  }
  if (pinned && current === generation) await toBottom();
}

function firstMatch(row: HTMLElement, words: readonly string[]): DOMRect | null {
  const wanted = words.map((word) => word.toLocaleLowerCase()).filter(Boolean);
  if (!wanted.length) return null;
  const walker = document.createTreeWalker(row, NodeFilter.SHOW_TEXT);
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    const text = (node.textContent ?? '').toLocaleLowerCase();
    for (const word of wanted) {
      const at = text.indexOf(word);
      if (at < 0) continue;
      const range = document.createRange();
      range.setStart(node, at);
      range.setEnd(node, at + word.length);
      return range.getBoundingClientRect();
    }
  }
  return null;
}

function chatRow(box: HTMLElement, key: string) {
  return box.querySelector<HTMLElement>(`[data-key="${CSS.escape(key)}"]`);
}

let revealRequest = 0;
async function reveal(key: string, words: readonly string[]) {
  const box = scroller.value;
  if (!box || !feed.value) return;
  const current = ++revealRequest;
  const blockKey = blocks.value.find((block) => block.type === 'message' && block.sourceKeys?.includes(key))?.key ?? key;
  found.value = blockKey;
  clearTimeout(foundTimer);
  if (!chatRow(box, blockKey)) await feed.value.reveal(blockKey, 'start');
  if (current !== revealRequest) return;
  const row = chatRow(box, blockKey);
  if (!row) {
    found.value = null;
    return;
  }
  const top = box.getBoundingClientRect().top;
  const match = row.offsetHeight > box.clientHeight ? firstMatch(row, words) : null;
  if (match) box.scrollTop += match.top - top - (box.clientHeight - match.height) / 2;
  else box.scrollTop += row.getBoundingClientRect().top - top - Math.max(0, (box.clientHeight - row.offsetHeight) / 2);
  foundTimer = setTimeout(() => (found.value = null), FOUND_MS);
}

watch(
  [messages, loading, seeking, reached],
  () => {
    const key = seeking.value;
    if (!key || loading.value) return;
    const present = messages.value.some((message) => message.key === key);
    if (!present && !acp && reached.value !== key) return;
    seeking.value = null;
    if (present) void reveal(key, seekWords);
  },
  { flush: 'post' },
);

const section = useTemplateRef<HTMLElement>('section');
let loaded = false;
let inView = true;
let shown = props.panel?.isVisible ?? true;
let stale = false;
let observer: IntersectionObserver | undefined;
let visibility: { dispose(): void } | undefined;

watch(
  focus,
  (target) => {
    if (!target) return;
    clearMessageFocus(target);
    seekWords = target.words;
    seeking.value = target.key;
    if (acp || messages.value.some((message) => message.key === target.key)) return;
    reach.value = target.key;
    if (loaded) void load();
  },
  { immediate: true },
);

watch(
  () => [props.harness, props.sessionId, session.value?.updated_at] as const,
  () => {
    if (loaded && !shown) {
      stale = true;
      return;
    }
    loaded = true;
    void load();
  },
  { immediate: true },
);

function chatReading(): { key?: string; offset: number; top: number } {
  const box = scroller.value;
  const top = box?.getBoundingClientRect().top ?? 0;
  const row = box && [...box.querySelectorAll<HTMLElement>('[data-key]')].find((item) => item.getBoundingClientRect().bottom > top);
  return { key: row?.dataset.key, offset: row ? row.getBoundingClientRect().top - top : 0, top: box?.scrollTop ?? 0 };
}

async function restoreChatReading(saved: ReturnType<typeof chatReading>, stillCurrent: () => boolean) {
  const box = scroller.value;
  if (!box?.clientHeight) return false;
  if (saved.key && !chatRow(box, saved.key)) await feed.value?.reveal(saved.key, 'start');
  if (!stillCurrent()) return false;
  const row = saved.key ? chatRow(box, saved.key) : null;
  box.scrollTop = row ? box.scrollTop + row.getBoundingClientRect().top - box.getBoundingClientRect().top - saved.offset : saved.top;
  return true;
}

useInboxChatContext(props.panelId, () => ({ ...chatReading(), draft: composer.value?.snapshotDraft() }));
const returning = computed(() => inboxChatReturn.value?.panel === props.panelId ? inboxChatReturn.value?.state : undefined);
let restoring: typeof returning.value;
async function restoreInboxReading() {
  const saved = returning.value;
  if (!saved || !shown || loading.value || restoring === saved) return;
  restoring = saved;
  try {
    if (!await restoreChatReading(saved, () => shown && returning.value === saved)) return;
    if (saved.draft) composer.value?.returnToDraft(saved.draft);
    inboxChatReturn.value = null;
  } finally {
    if (restoring === saved) restoring = undefined;
  }
}
watch([returning, loading, scroller, composer], restoreInboxReading, { flush: 'post' });

async function toBottom() {
  await nextTick();
  const el = scroller.value;
  if (!returning.value && shown && el?.clientHeight && !found.value && !seeking.value && !find.open.value) el.scrollTop = el.scrollHeight;
}

async function jumpToLatest() {
  if (jumpingToLatest.value) return;
  const request = ++revealRequest;
  clearTimeout(foundTimer);
  found.value = null;
  seeking.value = null;
  jumpingToLatest.value = true;
  try {
    const virtual = await feed.value?.revealLatest();
    if (request === revealRequest) latest.jump(virtual ? 'auto' : undefined);
  } finally {
    jumpingToLatest.value = false;
  }
}

async function resumeVisibleChat() {
  await nextTick();
  if (returning.value) await restoreInboxReading();
  if (!shown || !stale) return;
  stale = false;
  void load();
}

function syncVisibility() {
  const next = inView && (props.panel?.isVisible ?? true);
  if (next === shown) return;
  shown = next;
  if (shown) void resumeVisibleChat();
}

watch(
  () => view.value.kind,
  (kind, previous) => {
    if (kind === 'agents' && previous === 'settings' && (!props.panelId || shownPanels.value.has(props.panelId))) void toBottom();
  },
  { flush: 'post' },
);

onMounted(() => {
  drainRestored();
  if (acp && !loading.value) void toBottom();
  const element = section.value;
  if (!element) return;
  visibility = props.panel?.onDidVisibilityChange(() => {
    panelVisible.value = props.panel?.isVisible ?? true;
    syncVisibility();
  });
  observer = new IntersectionObserver((entries) => {
    const entry = entries.at(-1);
    if (!entry) return;
    inView = entry.isIntersecting;
    syncVisibility();
  });
  observer.observe(element);
});

async function copyCommand() {
  await copyText(command.value);
  copied.value = true;
  clearTimeout(copiedTimer);
  copiedTimer = setTimeout(() => (copied.value = false), COPIED_MS);
}

async function continueHere() {
  const current = session.value;
  const where = target.value;
  if (!current || !where || current.running) return;
  clearHandoff(current);
  await action.run(async () => {
    const ref = await continueInBerth(current, where);
    dock.openWhenListed(ref, externalKey(current), true);
  });
}

async function submit(text: string, viaVoice: boolean, uploads: AcpAttachmentUpload[] = []): Promise<boolean> {
  if (retiredGemini.value) return false;
  const terminal = props.terminal;
  if (!terminal || (!text && !uploads.length) || sending.value) return false;
  sending.value = true;
  const submittedQuotes = quotes.value;
  const body = submittedQuotes.length ? `${submittedQuotes.map((quote) => quote.text.trimEnd()).join('\n\n')}\n\n${text}` : text;
  try {
    if (acp) {
      await acp.send(body, uploads);
      void toBottom();
    } else if (agentId.value && turnRunning.value) {
      queuePrompt(agentId.value, body);
    } else {
      await sendInput(terminal, `\x1b[200~${body}\x1b[201~`);
      await sendInput(terminal, '\r');
    }
    consumePromptQuotes(terminal, submittedQuotes);
    if (viaVoice) spoken.value = new Set(spoken.value).add(text.trim());
    return true;
  } catch (e) {
    error.value = describeError(e);
    return false;
  } finally {
    sending.value = false;
  }
}

function fail(e: unknown) {
  composer.value?.notify(describeError(e));
}

function editQueued(id: number, text: string) {
  if (acp) void acp.editQueued(id, text).catch(fail);
  else if (agentId.value) editQueuedPrompt(agentId.value, id, text);
}

function removeQueued(id: number) {
  if (acp) void acp.removeQueued(id).catch(fail);
  else if (agentId.value) removeQueuedPrompt(agentId.value, id);
}

function sendQueuedNow(id: number) {
  if (acp) void acp.sendQueuedNow(id).catch(fail);
  else if (agentId.value) void sendQueuedPromptNow(agentId.value, id).catch(fail);
}

async function controlMcp(server: string, action: AcpMcpAction) {
  await acp?.controlMcp(server, action);
}

async function refreshMcp() {
  await acp?.refreshMcp().catch(fail);
}

function noteResolved(note: Omit<FeedNote, 'id' | 'afterKey'>) {
  const afterKey = blocks.value.at(-1)?.key;
  if (afterKey) notes.value = [...notes.value, { ...note, id: ++noteId, afterKey }];
}

function retry() {
  error.value = null;
  if (acp) void acp.reload();
  else void load();
}

async function onKeydown(event: KeyboardEvent) {
  if ((event.ctrlKey || event.metaKey) && !event.shiftKey && !event.altKey && event.key.toLowerCase() === 'f') {
    event.preventDefault();
    await find.show();
    findBar.value?.focus();
  } else if (event.key === 'Escape' && turnRunning.value && !event.defaultPrevented && !find.open.value) void stop();
}

async function stop() {
  if (!props.terminal) return;
  try {
    if (acp) await cancelAcpTurn(props.sessionId);
    else await sendInput(props.terminal, props.harness === 'grok' ? '\x03' : '\x1b');
  } catch (e) {
    error.value = describeError(e);
  }
}

function openSubagent(callId: string) {
  savedSubagentReading = chatReading();
  openedCall.value = callId;
}

async function closeSubagent() {
  openedCall.value = null;
  await nextTick();
  const saved = savedSubagentReading;
  savedSubagentReading = undefined;
  if (saved) await restoreChatReading(saved, () => !openedCall.value);
}

watch(messages, async () => {
  if (acp && panelVisible.value && !latest.away.value) await toBottom();
});

watch(
  () => messages.value.at(-1)?.key,
  (now, before) => {
    if (before && now !== before) latest.markUnseen();
  },
  { flush: 'sync' },
);

watch(
  () => queued.value.length,
  (now, before) => {
    if (now > before) void toBottom();
  },
);

onBeforeUnmount(() => {
  revealRequest++;
  clearTimeout(copiedTimer);
  clearTimeout(foundTimer);
  observer?.disconnect();
  visibility?.dispose();
});
</script>

<template>
  <section ref="section" class="conversation chat-view vr-font-scope" :style="{ '--vr-font-scale': chatFontScale }" tabindex="-1" data-testid="conversation-view" :data-session-id="sessionId" :data-harness="harness" @keydown="onKeydown" @wheel="onWheel">
    <header v-if="!terminal" class="head">
      <div class="meta">
        <VTag v-if="harness" class="chip" severity="secondary" rounded :value="t(`workbench.external.harness.${harness}`)" />
        <VTag v-if="session" v-tooltip="session.cwd" class="chip mono" severity="secondary" rounded :value="forwardSlashes(session.cwd)">
          <template #icon><FolderOpen :size="12" /></template>
        </VTag>
        <VTag v-if="session?.branch" class="chip mono" severity="secondary" rounded :value="session.branch">
          <template #icon><GitBranch :size="12" /></template>
        </VTag>
        <VTag v-if="session" v-tooltip="formatDate(session.updated_at)" class="chip" severity="secondary" rounded :value="formatRelative(session.updated_at)" />
        <VTag v-if="session" class="chip" severity="secondary" rounded :value="externalOrigin(session)" data-testid="conversation-origin">
          <template #icon><SquareTerminal :size="12" /></template>
        </VTag>
      </div>
      <div class="actions">
        <VButton size="small" :disabled="!canContinue" :loading="action.busy.value" data-testid="conversation-continue" @click="continueHere">
          <Play :size="13" />
          {{ t('workbench.external.continue') }}
        </VButton>
        <VButton v-tooltip="command" size="small" severity="secondary" outlined data-testid="conversation-copy" @click="copyCommand">
          <Check v-if="copied" :size="13" />
          <Copy v-else :size="13" />
          {{ copied ? t('workbench.external.copied') : t('workbench.external.copyResume') }}
        </VButton>
        <code class="command mono">{{ command }}</code>
      </div>
      <p v-if="running && session?.in_berth" class="hint" data-testid="conversation-in-terminal">{{ t('workbench.external.liveInTerminal') }}</p>
      <p v-else-if="running" class="warning" role="alert" data-testid="conversation-running-warning"><TriangleAlert :size="13" />{{ t('workbench.external.stillOpen') }}</p>
      <p v-else-if="session && !target" class="hint" data-testid="conversation-no-project">{{ t('workbench.external.noProject') }}</p>
      <p v-else-if="target" class="hint" data-testid="conversation-target">{{ t('workbench.external.continuesIn', { project: target.projectName, branch: target.branch }) }}</p>
      <VMessage v-if="continueError" severity="error" size="small" data-testid="conversation-error">{{ continueError }}</VMessage>
    </header>
    <PlanStrip :plan="todos" :phases="phases" />
    <SubagentView v-if="opened && harness" :harness="harness" :session-id="sessionId" :agent="opened" :agent-label="agentLabel" :root="root" :panel-id="panelId" :now="now" @close="closeSubagent" />
    <div v-show="!opened" class="body" :style="column.style.value" data-testid="chat-body">
      <div class="scroll-box">
        <div ref="scroller" class="scroll" data-testid="conversation-scroll">
          <ChatStates v-if="loading" class="column" state="loading" />
          <ChatStates v-else-if="shownError" class="column" state="error" :message="shownError" :can-show-terminal="!!terminal" :can-show-agent-log="!!acp" @retry="retry" @show-terminal="showViewInActivePanel('terminal')" @show-agent-log="agentLogFor = sessionId" />
          <ChatStates v-else-if="!messages.length" class="column" state="empty" />
          <ChatFeed v-else ref="feed" class="column" :blocks="blocks" :render-all="find.open.value" :stick-to-end="(jumpingToLatest || !latest.away.value) && !found && !seeking && !returning && !opened" :harness="feedHarness" :agent-label="agentLabel" :root="root" :place="place" :panel-id="panelId" :agent-id="agentId" :checkpoint-of="checkpointOf" :rewind-of="rewindOf" :spoken="spoken" :subagent-of="subagentOf" :now="now" :found="found" :notes="notes" :working-since="workingSince" :queued="queued" :can-send-now="canSendNow" @restored="loadCheckpoints" :rewind="rewindTo" @open-subagent="openSubagent" @edit-queued="editQueued" @remove-queued="removeQueued" @send-queued-now="sendQueuedNow" />
        </div>
        <JumpToLatest v-if="latest.away.value" :unseen="latest.unseen.value" @jump="jumpToLatest" />
      </div>
      <FeedbackCard v-if="terminal && request" class="column" :session="terminal" :request="request" :agent-label="agentLabel" :place="place" :questions="acp?.session.value?.caps.questions" :panel-id="panelId" @resolved="noteResolved" />
      <SubagentStrip v-if="stripAgents.length" class="column" :agents="stripAgents" :now="now" @open="openSubagent" />
      <ChatFindBar v-if="find.open.value" ref="findBar" v-model="find.query.value" :index="find.index.value" :total="find.total.value" @step="find.step" @close="find.hide" />
      <VMessage v-if="retiredGemini" class="column" severity="info" size="small" data-testid="retired-gemini-chat">{{ t('chat.retiredGemini') }}</VMessage>
      <ChatComposer v-else-if="terminal" ref="composer" :panel-id="panelId" :messages="liveMessages" :suggestion="suggestion" :model-chip="modelChip" :sending="sending" :slash-source="slashSource" :stop="turnRunning ? stop : null" :send="submit" :quotes="quotes" :caps="acp?.session.value?.caps ?? null" :options="acp?.session.value?.options ?? []" :mcp="acp?.session.value?.mcp ?? []" :refresh-mcp="refreshMcp" :control-mcp="controlMcp" :worktree-id="agent?.worktree_id ?? null" :context="context" @unquote="(label) => terminal && removePromptQuote(terminal, label)" @option="(id, value) => acp?.setOption(id, value).catch(fail)" />
      <template v-if="column.box.value && !column.phone.value">
        <div
          v-for="edge in COLUMN_EDGES"
          :key="edge"
          v-tooltip="t('chat.column.hint')"
          class="column-handle vr-wide-only"
          role="separator"
          aria-orientation="vertical"
          tabindex="0"
          :data-edge="edge"
          :data-dragging="column.dragging.value === edge || undefined"
          :aria-label="t(`chat.column.${edge}`)"
          :aria-valuenow="edgeX(edge)"
          aria-valuemin="0"
          :aria-valuemax="column.track.value ?? 0"
          :data-testid="`chat-column-${edge}-handle`"
          :style="{ left: `${handleX(edge)}px` }"
          @pointerdown="column.startDrag(edge, $event)"
          @dblclick="column.reset"
          @keydown="column.nudge(edge, $event)"
        />
      </template>
    </div>
  </section>
</template>

<style scoped>
.conversation {
  outline: none;
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
  font-size: var(--vr-font-size-sm);
  background: var(--vr-theme-chat-bg, var(--vr-color-surface));
  color: var(--vr-theme-chat-text, var(--vr-color-text));
  --rc-chat-link: var(--vr-theme-link);
  --rc-chat-code-bg: var(--vr-theme-code-bg);
  --rc-chat-code-text: var(--vr-theme-code-text);
}

.head {
  display: flex;
  flex: none;
  flex-direction: column;
  gap: var(--vr-space-2);
  padding: var(--vr-space-3) var(--vr-space-4);
  border-bottom: 1px solid var(--vr-color-border);
}

.meta,
.actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-1) var(--vr-space-2);
}

.chip {
  max-width: 100%;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.mono {
  font-family: var(--vr-font-mono);
}

.command {
  font-size: var(--vr-font-size-2xs);
  color: var(--vr-color-text-muted);
  user-select: all;
}

.warning,
.hint {
  display: flex;
  align-items: center;
  gap: var(--vr-space-1);
  margin: 0;
  font-size: var(--vr-font-size-xs);
}

.warning {
  color: var(--vr-color-danger);
}

.hint {
  color: var(--vr-color-text-muted);
}

.scroll {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  scrollbar-gutter: stable;
  padding: var(--vr-space-6) 0 var(--vr-space-4);
}

.scroll-box {
  position: relative;
  display: flex;
  flex: 1;
  flex-direction: column;
  min-height: 0;
}

.body {
  position: relative;
  display: flex;
  flex: 1;
  flex-direction: column;
  min-height: 0;
}

.column {
  box-sizing: border-box;
  width: var(--chat-column-width, auto);
  margin-left: var(--chat-column-left, var(--vr-space-4));
  margin-right: var(--vr-space-4);
}

.column-handle {
  position: absolute;
  top: 0;
  bottom: 0;
  z-index: 1;
  width: 6px;
  margin-left: -3px;
  cursor: col-resize;
  touch-action: none;
}

.column-handle:hover,
.column-handle:focus-visible,
.column-handle[data-dragging] {
  outline: none;
  background: var(--vr-color-nav-active);
}

</style>
