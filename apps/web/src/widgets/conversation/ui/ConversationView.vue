<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, shallowRef, useTemplateRef, watch, watchPostEffect, type ShallowRef } from 'vue';
import type { DockviewPanelApi } from 'dockview-vue';
import { Bot, Check, Copy, FolderOpen, GitBranch, Play, SquareTerminal, TriangleAlert } from '../../../shared/ui/icons';
import { VButton, VMessage, VTag, useIsPhone, vTooltip } from '../../../shared/ui/kit';
import { copyText } from '../../../shared/lib/atlassian';
import { profileFamily } from '../../../shared/api/providers';
import { acpRewind, acpSlashCommands, AGENT_KIND_LABEL, clearHandoff, clearMessageFocus, messageFocusOf, continueInBerth, handoffOf, externalKey, externalOrigin, isChat, externalTarget, checkpointsByPrompt, listCheckpoints, modelLabel, readTranscript, resumeCommand, useExternalSessions, type AcpMcpAction, type Checkpoint, type Harness, type TranscriptMessage, describeError, useBerth, useAction, useSessionDock, derivePhases, derivePlan, PlanStrip, deriveSubagents, stripVisible, sendInput, useFeedbackRequest, sessionKey, cancelAcpTurn, useChat, useContextFill, clearRestored, holdRestored, restoredPrompts, useSessionStates, consumePromptQuotes, promptQuotesOf, removePromptQuote, editQueuedPrompt, queuePrompt, queuedPromptsOf, removeQueuedPrompt, sendQueuedPromptNow, type AcpAttachmentUpload, type SessionRef, type SlashSource, type Subagent } from '../../../entities/session';
import { inboxChatReturn, useInboxChatContext } from '../../../features/attention';
import { isAvailable, showViewInActivePanel, worktreeOf } from '../../../features/session-view-switch';
import { cleanLinkText, openLink, parseLinkHref } from '../../../features/open-link';
import { LinkMenu, type LinkOps } from '../../../features/link-menu';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { useSettings } from '../../../shared/config/settings/store';
import { agentLogFor } from '../../../shared/model/agentLog';
import { view } from '../../../shared/model/nav';
import { chatBlocks } from '../model/chatBlocks';
import { composerDraftFor } from '../model/composerDrafts';
import { chatFocusMode, setChatFocusMode } from '../model/chatFocus';
import { sessionActivities } from '../model/sessionActivities';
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
import PhoneSheet from '../../../shared/ui/PhoneSheet.vue';
import SubagentGroup from './SubagentGroup.vue';
import SubagentView from './SubagentView.vue';
import JumpToLatest from '../../../shared/ui/jump-to-latest/JumpToLatest.vue';
import { useJumpToLatest } from '../../../shared/ui/jump-to-latest/useJumpToLatest';

const TAIL = 200;
const PIN_PX = 48;
const OLDER_EDGE_PX = 96;
const COPIED_MS = 1500;
const FOUND_MS = 1600;

const props = defineProps<{ harness: Harness | 'acp'; sessionId: string; terminal?: SessionRef; panelId?: string; panel?: DockviewPanelApi }>();

const { t, formatRelative, formatDate } = useI18n();
const external = useExternalSessions();
const berth = useBerth();
const dock = useSessionDock();
const phone = useIsPhone();
const action = useAction();
const scroller = useTemplateRef<HTMLElement>('scroller');
const feed = useTemplateRef<InstanceType<typeof ChatFeed>>('feed');
const column = useChatColumn(scroller);
function canFollowEnd() {
  return !tabReading.value?.anchor && !found.value && !seeking.value && !returning.value && !opened.value && !historyPaging.value && !acp?.hasNewer.value;
}
const latest = useJumpToLatest(scroller, PIN_PX, {
  stickOnShrink: () => shown && !feed.value?.hasSelection && canFollowEnd(),
});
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
  if (!event.ctrlKey) {
    if (event.deltaY < 0) rememberScrollIntent();
    else if (event.deltaY > 0) cancelTabReading();
    return;
  }
  if (event.deltaY === 0) return;
  event.preventDefault();
  zoomChat(event.deltaY < 0 ? 1 : -1);
}
const panelVisible = shallowRef(props.panel?.isVisible ?? true);
const acp = props.harness === 'acp' ? useChat(props.sessionId, () => panelVisible.value) : null;
const harness = computed<Harness | null>(() => (props.harness === 'acp' ? null : props.harness));
const transcript = shallowRef<TranscriptMessage[]>([]);
const liveMessages = computed(() => acp?.messages.value ?? transcript.value);
const messages = computed<TranscriptMessage[]>((previous) => !panelVisible.value && previous ? previous : liveMessages.value);
const loadingTranscript = shallowRef(!acp);
const loading = computed(() => acp?.loading.value ?? loadingTranscript.value);
const error = shallowRef<string | null>(null);
const shownError = computed(() => error.value ?? acp?.error.value ?? null);
const copied = shallowRef(false);
const request = props.terminal ? useFeedbackRequest(props.terminal) : null;
const composerDraft = composerDraftFor(props.panelId);
const { sending } = composerDraft;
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
const findThought = shallowRef<string | null>(null);
const detailFocus = shallowRef<string | null>(null);
const seekError = shallowRef<string | null>(null);
let foundTimer: ReturnType<typeof setTimeout> | undefined;

let generation = 0;
let copiedTimer: ReturnType<typeof setTimeout> | undefined;

const session = computed(() => (harness.value ? external?.anyByKey.value.get(externalKey({ harness: harness.value, id: props.sessionId })) : undefined));
const target = computed(() => (session.value ? externalTarget(session.value, berth?.entities.value) : null));
const running = computed(() => session.value?.running ?? false);
const savedAntigravityHistory = computed(() => harness.value === 'antigravity' &&
  ((props.panelId && dock.savedHistoryTabs.value.has(props.panelId)) || [...(berth?.entities.value.agents.values() ?? [])].some((owner) =>
    owner.acp_provider === 'antigravity' && owner.session_id === props.sessionId && isChat(owner))));
const agentId = computed(() => (props.terminal && 'Agent' in props.terminal ? props.terminal.Agent : null));
const agent = computed(() => (agentId.value ? berth?.entities.value.agents.get(agentId.value) : undefined));
const retiredGemini = computed(() => Boolean(acp && agent.value?.acp_provider === 'gemini'));
const states = useSessionStates();
const sessionState = computed(() => (props.terminal ? states.value.get(sessionKey(props.terminal)) : undefined));
const terminalContext = useContextFill(() => (!acp && props.terminal && 'Agent' in props.terminal ? sessionKey(props.terminal) : null));
const compacting = computed(() => acp?.session.value?.compacting === true);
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
const canContinue = computed(() => !!session.value && !!target.value && !running.value && !savedAntigravityHistory.value && !action.busy.value && handoff.value?.state !== 'pending');

const root = computed(() => {
  const own = agent.value ? berth?.entities.value.worktrees.get(agent.value.worktree_id)?.path : undefined;
  return own ?? (props.panelId ? worktreeOf(props.panelId)?.path : undefined) ?? session.value?.cwd ?? null;
});
const agentLabel = computed(() => {
  const own = agent.value;
  if (own) {
    const provider = isChat(own) ? own.acp_provider : null;
    if (!provider) return AGENT_KIND_LABEL[own.kind];
    const family = profileFamily(provider);
    if (family) return AGENT_KIND_LABEL[family];
    return Object.entries(AGENT_KIND_LABEL).find(([kind]) => kind === provider)?.[1] ?? provider;
  }
  return harness.value ? t(`workbench.external.harness.${harness.value}`) : AGENT_KIND_LABEL.acp;
});
const feedHarness = computed(() => agent.value?.acp_provider ?? agent.value?.kind ?? harness.value);
const roster = computed(() => deriveSubagents(messages.value, live.value));
const activities = computed(() => sessionActivities(messages.value, live.value));
const runningAgents = computed<Subagent[]>(() => {
  if (!acp) return roster.value.all.filter((agent) => agent.state === 'running');
  if (!sessionState.value?.alive) return [];
  return Object.entries(acp.session.value?.subagents ?? {}).map(([callId, child]) => ({
    callId, description: child.group ? t('chat.subagents.batch') : child.name,
    kind: child.role, group: child.group, model: null, background: true,
    startedAt: null, turn: 0, state: 'running',
  }));
});
const activityCount = computed(() => runningAgents.value.length + activities.value.length);
const activityTarget = computed(() => phone.value && props.panelId && activityCount.value > 0 && panelVisible.value
  ? `[data-activity-panel="${encodeURIComponent(props.panelId)}"]` : null);
const activityLabel = computed(() => {
  if (activities.value.length) return t('chat.childActivities.toggle');
  if (runningAgents.value.every(agent => agent.group)) return t('chat.subagents.batches');
  if (runningAgents.value.some(agent => agent.group)) return t('chat.childActivities.toggle');
  return t('chat.childActivities.subagents');
});
const activityOpen = shallowRef(false);
watch(activityTarget, (shown) => {
  if (!shown) activityOpen.value = false;
});
const blocks = computed(() => {
  const ordered = chatBlocks(messages.value, { focusMode: chatFocusMode.value, separateAnswers: agent.value?.kind === 'codex' });
  return ordered.filter((block) => block.type !== 'subagents');
});
const promptCount = computed(() => blocks.value.filter((block) => block.type === 'prompt').length);
const hiddenThoughtCount = computed(() =>
  chatFocusMode.value ? messages.value.filter((message) => message.thought).length : 0,
);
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
const find = useChatFind(scroller, () => blocks.value, () => panelVisible.value, acp ? {
  search: async (query, cancelled) => {
    const hiddenThoughts = chatFocusMode.value
      ? new Set(acp.items.value.filter((row) => 'Thought' in row.item).map((row) => row.seq))
      : null;
    const matches = (await acp.search(query, cancelled))
      .filter((seq) => !hiddenThoughts?.has(seq))
      .map((seq) => `acp:${seq}`);
    const term = query.toLocaleLowerCase();
    const terminalMatches = liveMessages.value.filter((message) => !message.key.startsWith('acp:') &&
      [message.text, message.tool, message.markdown].some((text) => text?.toLocaleLowerCase().includes(term)));
    return [...terminalMatches.map((message) => message.key), ...matches];
  },
  reveal: (key, query, cancelled) => key.startsWith('acp:') ? seekAcp(key, [query], cancelled) : reveal(key, [query], cancelled),
  change: () => acp.change.value * 2 + (chatFocusMode.value ? 1 : 0),
} : undefined);
const findBar = useTemplateRef<InstanceType<typeof ChatFindBar>>('findBar');
const openedCall = shallowRef<string | null>(null);
const childDrafts = new Map<string, ShallowRef<string>>();
function childDraft(callId: string) {
  const saved = childDrafts.get(callId);
  if (saved) return saved;
  const draft = shallowRef('');
  childDrafts.set(callId, draft);
  return draft;
}
const opened = computed(() => (openedCall.value ? subagentOf.value.get(openedCall.value) : undefined));
let subagentTrigger: HTMLElement | null = null;
let savedSubagentReading: ReturnType<typeof chatReading> | undefined;
const checkpointOf = computed(() => new Map([...checkpointsByPrompt(messages.value, checkpoints.value)].filter(([, checkpoint]) => checkpoint.changed)));
const composer = useTemplateRef<InstanceType<typeof ChatComposer>>('composer');
watchPostEffect(() => {
  if (composer.value) dock.createdInputFocus(props.panelId)?.(composer.value.focus);
});
watch([composer, quotes], ([input, next], [previousInput, previous]) => {
  if (input && next.length && (input !== previousInput || next.some((quote) => !previous.includes(quote)))) input.focus();
}, { flush: 'post' });
async function rewindTo(seq: number, text: string) {
  const pointer = messages.value.find((message) => message.key === `acp:${seq}`)?.acpDetail;
  const original = pointer && acp ? (await acp.detailText(pointer.seq, pointer.id)).text : text;
  await acpRewind(props.sessionId, seq);
  holdRestored(props.sessionId, [original]);
}
const held = computed(() => (acp && agent.value && isChat(agent.value) ? restoredPrompts(props.sessionId) : undefined));
watch([composer, held], ([input, restored]) => {
  if (!input || !restored) return;
  clearRestored(props.sessionId);
  input.restore(restored.texts, restored.attachments);
}, { flush: 'post' });
const rewindOf = computed(() => (acp?.session.value?.caps.rewind && !turnRunning.value ? acp.rewinds.value : undefined));
const slashSource = computed<SlashSource | null>(() => {
  if (acp) {
    const provider = agent.value?.acp_provider ?? agent.value?.kind ?? null;
    const activeHarness: Harness | null = provider === 'claude' || provider === 'codex' || provider === 'grok' || provider === 'antigravity' ? provider : harness.value;
    return { acpAgent: props.sessionId, commands: acpSlashCommands(acp.session.value?.commands ?? [], activeHarness), harness: activeHarness, cwd: root.value };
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

function firstMatch(row: HTMLElement, words: readonly string[]): Range | null {
  const wanted = words.map((word) => word.toLocaleLowerCase()).filter(Boolean);
  if (!wanted.length) return null;
  const walker = document.createTreeWalker(row, NodeFilter.SHOW_TEXT, {
    acceptNode: (node) => node.parentElement?.getClientRects().length ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_REJECT,
  });
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    const text = (node.textContent ?? '').toLocaleLowerCase();
    for (const word of wanted) {
      const at = text.indexOf(word);
      if (at < 0 || at + word.length > node.textContent!.length) continue;
      const range = document.createRange();
      range.setStart(node, at);
      range.setEnd(node, at + word.length);
      return range;
    }
  }
  return null;
}

function chatRow(box: HTMLElement, key: string) {
  return box.querySelector<HTMLElement>(`[data-key="${CSS.escape(key)}"]`);
}

function resolveBlockKey(key: string) {
  return blocks.value.find((block) =>
    (block.type === 'message' && block.sourceKeys?.includes(key)) ||
    (block.type === 'tools' && block.calls.some((call) => call.message.key === key || call.details.some((entry) => entry.key === key)))
  )?.key ?? key;
}

let revealRequest = 0;
let detailWords: readonly string[] = [];
async function reveal(key: string, words: readonly string[], cancelled: () => boolean = () => false) {
  const box = scroller.value;
  if (!box || !feed.value || cancelled()) return;
  const current = ++revealRequest;
  const blockKey = resolveBlockKey(key);
  const targetKey = key.replace(/:(?:output|diff)$/, '');
  const isThought = blocks.value.some((block) => block.key === blockKey && block.type === 'message' && block.message.thought);
  found.value = blockKey;
  findThought.value = find.open.value && isThought ? blockKey : null;
  detailFocus.value = null;
  clearTimeout(foundTimer);
  if (blocks.value.some((block) => block.key === blockKey && block.type === 'tools')) feed.value.openTool(blockKey);
  if (!chatRow(box, blockKey)) await feed.value.reveal(blockKey, 'start');
  await nextTick();
  if (current !== revealRequest || cancelled()) {
    if (!find.open.value) findThought.value = null;
    return;
  }
  const row = matchRow(box, blockKey, targetKey);
  if (!row) {
    found.value = null;
    findThought.value = null;
    return;
  }
  const match = positionMatch(box, row, words);
  if (!match && words.length && messages.value.some((message) => message.key === targetKey && message.acpDetail)) {
    detailWords = words;
    detailFocus.value = targetKey;
  }
  foundTimer = setTimeout(() => {
    found.value = null;
    if (!find.open.value) CSS.highlights?.delete('chat-find-current');
  }, FOUND_MS);
}

function matchRow(box: HTMLElement, blockKey: string, key: string) {
  const row = chatRow(box, blockKey);
  return row?.querySelector<HTMLElement>(`[data-message-key="${CSS.escape(key)}"]`) ?? row;
}

function positionMatch(box: HTMLElement, row: HTMLElement, words: readonly string[]): Range | null {
  const top = box.getBoundingClientRect().top;
  const match = words.length ? firstMatch(row, words) : null;
  if (match) {
    const rect = match.getBoundingClientRect();
    box.scrollTop += rect.top - top - (box.clientHeight - rect.height) / 2;
    if (acp && typeof Highlight !== 'undefined') CSS.highlights.set('chat-find-current', new Highlight(match));
  } else box.scrollTop += row.getBoundingClientRect().top - top - Math.max(0, (box.clientHeight - row.offsetHeight) / 2);
  return match;
}

async function detailReady() {
  const key = detailFocus.value;
  if (!key) return;
  await nextTick();
  const box = scroller.value;
  if (key !== detailFocus.value || !box || !shown) return;
  const row = matchRow(box, resolveBlockKey(key), key);
  if (row) {
    positionMatch(box, row, detailWords);
    if (!find.open.value) {
      clearTimeout(foundTimer);
      foundTimer = setTimeout(() => { found.value = null; CSS.highlights?.delete('chat-find-current'); }, FOUND_MS);
    }
  }
}

let seekVersion = 0;
watch(find.open, (isOpen) => {
  if (isOpen) return;
  const thought = findThought.value;
  findThought.value = null;
  if (thought && found.value === thought) found.value = null;
});

watch(find.query, () => {
  findThought.value = null;
  if (!acp) return;
  seekVersion++;
  seeking.value = null;
  detailFocus.value = null;
});
async function seekAcp(key: string, words: readonly string[], cancelled: () => boolean = () => false) {
  const seq = Number(/^acp:(\d+)/.exec(key)?.[1]);
  if (!acp || !Number.isSafeInteger(seq)) return;
  const current = ++seekVersion;
  const stale = () => current !== seekVersion || cancelled();
  seeking.value = key;
  seekError.value = null;
  try {
    if (!await acp.reach(seq, stale)) {
      if (!stale()) throw new Error(t('chat.history.missing'));
      return;
    }
    await nextTick();
    if (!stale()) await reveal(key, words, stale);
  } finally {
    if (current === seekVersion) seeking.value = null;
  }
}

watch(
  [messages, loading, seeking, reached],
  () => {
    const key = seeking.value;
    if (!key || loading.value || acp) return;
    const present = messages.value.some((message) => message.key === key);
    if (!present && reached.value !== key) return;
    seeking.value = null;
    if (present) void reveal(key, seekWords);
  },
  { flush: 'post' },
);

const section = useTemplateRef<HTMLElement>('section');
const linkOps: LinkOps = {
  parse: (raw) => parseLinkHref(raw, root.value ?? undefined),
  text: cleanLinkText,
  open: (target, prefer) => openLink(target, { from: props.panelId, prefer }),
};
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
    if (acp) {
      void seekAcp(target.key, target.words).catch((e) => { seekError.value = describeError(e); });
      return;
    }
    seekWords = target.words;
    seeking.value = target.key;
    if (messages.value.some((message) => message.key === target.key)) return;
    reach.value = target.key;
    if (loaded) void load();
  },
  { immediate: true },
);

watch(
  () => [props.harness, props.sessionId, session.value?.updated_at] as const,
  () => {
    if (!shown) {
      stale = true;
      return;
    }
    loaded = true;
    void load();
  },
  { immediate: true },
);

function chatReading(includeParagraph = false): { key?: string; offset: number; top: number; paragraph?: { index: number; offset: number } } {
  const box = scroller.value;
  const viewport = box?.getBoundingClientRect();
  const top = viewport?.top ?? 0;
  const visible = box && [...box.querySelectorAll<HTMLElement>('[data-key]')].filter((item) => item.getBoundingClientRect().bottom > top);
  const row = visible?.find((item) => item.dataset.block !== 'turn') ?? visible?.[0];
  const paragraphs = includeParagraph && row ? [...row.querySelectorAll('p')] : [];
  const index = paragraphs.findIndex((p) => p.getBoundingClientRect().bottom > top && p.getBoundingClientRect().top < (viewport?.bottom ?? top));
  const paragraph = paragraphs[index];
  return {
    key: row?.dataset.key, offset: row ? row.getBoundingClientRect().top - top : 0, top: box?.scrollTop ?? 0,
    paragraph: paragraph ? { index, offset: paragraph.getBoundingClientRect().top - top } : undefined,
  };
}

async function restoreChatReading(saved: ReturnType<typeof chatReading>, stillCurrent: () => boolean) {
  const box = scroller.value;
  if (!box?.clientHeight) return false;
  const key = saved.key ? resolveBlockKey(saved.key.replace(/:tools$/, '')) : undefined;
  const paragraph = saved.paragraph;
  const offset = paragraph ? (row: HTMLElement) => {
    const node = row.querySelectorAll('p')[paragraph.index];
    return node ? paragraph.offset - (node.getBoundingClientRect().top - row.getBoundingClientRect().top) : saved.offset;
  } : saved.offset;
  if (key && await feed.value?.hold(key, offset, stillCurrent)) return true;
  if (!stillCurrent()) return false;
  box.scrollTop = saved.top;
  return true;
}

const historyPaging = shallowRef(false);
const sawOlder = shallowRef(false);
const tabReading = shallowRef<{ anchor?: ReturnType<typeof chatReading>; input: number }>();
const visibilityRevision = shallowRef(0);
let lastTop = 0;
let scrollIntent = 0;
let scrollInputVersion = 0;
let scrollGeometry: { width: number; height: number; content: number } | undefined;

function cancelTabReading() {
  scrollInputVersion++;
  tabReading.value = undefined;
}

function rememberScrollIntent() {
  scrollIntent = Date.now();
  cancelTabReading();
}

function onScrollPointerDown(event: PointerEvent) {
  const box = scroller.value;
  if (box && event.clientX >= box.getBoundingClientRect().left + box.clientWidth) rememberScrollIntent();
}

function onScroll() {
  const box = scroller.value;
  const top = box?.scrollTop ?? 0;
  const upwards = top + 1 < lastTop;
  if (box?.clientHeight && shown) {
    const geometry = { width: box.clientWidth, height: box.clientHeight, content: box.scrollHeight };
    if (tabReading.value && !tabReading.value.anchor && upwards && box.scrollHeight - box.clientHeight - top >= PIN_PX &&
        scrollGeometry?.width === geometry.width && scrollGeometry.height === geometry.height && scrollGeometry.content === geometry.content) cancelTabReading();
    scrollGeometry = geometry;
  }
  lastTop = top;
  if (upwards && top <= OLDER_EDGE_PX && Date.now() - scrollIntent < 700 &&
      !find.open.value && !found.value && !seeking.value && !acp?.pageError.value) {
    scrollIntent = 0;
    void loadAdjacent('older');
  }
}

async function loadAdjacent(direction: 'older' | 'newer', event?: MouseEvent) {
  if (!acp || !shown || historyPaging.value || !(direction === 'older' ? acp.hasOlder.value : acp.hasNewer.value)) return;
  const box = scroller.value;
  let saved: ReturnType<typeof chatReading> | undefined;
  cancelTabReading();
  let inputVersion = scrollInputVersion;
  const wantedView = revealRequest;
  const focusAtStart = event?.detail === 0 ? document.activeElement : null;
  historyPaging.value = true;
  try {
    if (!await acp.adjacent(direction, () => {
      saved = chatReading();
      inputVersion = scrollInputVersion;
    }) || !saved) return;
    if (direction === 'older') sawOlder.value = true;
    await nextTick();
    if (box && shown && wantedView === revealRequest) {
      await restoreChatReading(saved, () => shown && wantedView === revealRequest && inputVersion === scrollInputVersion);
      lastTop = box.scrollTop;
      if (focusAtStart && saved.key && [document.body, focusAtStart].includes(document.activeElement as HTMLElement)) {
        const viewport = box.getBoundingClientRect();
        const control = focusAtStart.getBoundingClientRect();
        if (!focusAtStart.isConnected || control.bottom <= viewport.top || control.top >= viewport.bottom) {
          const key = resolveBlockKey(saved.key.replace(/:tools$/, ''));
          const row = chatRow(box, key);
          row?.setAttribute('tabindex', '-1');
          row?.setAttribute('data-history-anchor', '');
          row?.focus({ preventScroll: true });
        }
      }
    }
  } finally {
    historyPaging.value = false;
  }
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
watch([returning, found, seeking, find.open, opened, () => acp?.hasNewer.value], (states) => {
  if (tabReading.value && !tabReading.value.anchor && states.some(Boolean)) cancelTabReading();
});

async function toBottom() {
  await nextTick();
  const el = scroller.value;
  if (!feed.value?.hasSelection && !tabReading.value?.anchor && !returning.value && shown && el?.clientHeight && !found.value && !seeking.value && !find.open.value && !acp?.hasNewer.value) el.scrollTop = el.scrollHeight;
}

async function jumpToLatest() {
  if (jumpingToLatest.value) return;
  cancelTabReading();
  const request = ++revealRequest;
  seekVersion++;
  detailFocus.value = null;
  jumpingToLatest.value = true;
  acp?.goLatest();
  await nextTick();
  clearTimeout(foundTimer);
  found.value = null;
  findThought.value = null;
  seeking.value = null;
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
  loaded = true;
  void load();
}

watch([visibilityRevision, feed], async ([revision], _, onCleanup) => {
  const saved = tabReading.value;
  const box = scroller.value;
  if (!saved || !shown || !feed.value || !box?.clientHeight) return;
  let active = true;
  onCleanup(() => { active = false; });
  const current = () => active && revision === visibilityRevision.value && shown && saved.input === scrollInputVersion &&
    !returning.value && !found.value && !seeking.value && !find.open.value && !opened.value;
  if (current()) {
    if (saved.anchor) await restoreChatReading(saved.anchor, current);
    else if (!acp?.hasNewer.value) box.scrollTop = box.scrollHeight;
  }
  if (saved.anchor && active && revision === visibilityRevision.value && tabReading.value === saved) tabReading.value = undefined;
}, { flush: 'post' });

function captureTabReading() {
  const box = scroller.value;
  if (!box?.clientHeight || tabReading.value?.input === scrollInputVersion) return;
  const readingHistory = acp?.hasNewer.value || box.scrollHeight - box.clientHeight - box.scrollTop >= PIN_PX;
  tabReading.value = { anchor: readingHistory ? chatReading(true) : undefined, input: scrollInputVersion };
}

function syncVisibility() {
  const next = view.value.kind === 'agents' && inView && (props.panel?.isVisible ?? true);
  if (next === shown) return;
  if (!next) captureTabReading();
  shown = next;
  visibilityRevision.value++;
  if (shown) void resumeVisibleChat();
}

watch(() => view.value.kind, syncVisibility, { flush: 'sync' });

onMounted(() => {
  if (acp && !loading.value && !feed.value?.virtualized) void toBottom();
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
  if (!current || !where || !canContinue.value) return;
  clearHandoff(current);
  await action.run(async () => {
    const ref = await continueInBerth(current, where);
    dock.openWhenListed(ref, externalKey(current), true);
  });
}

async function submit(text: string, viaVoice: boolean, uploads: AcpAttachmentUpload[] = []): Promise<boolean> {
  if (retiredGemini.value || compacting.value) return false;
  const terminal = props.terminal;
  if (!terminal || (!text && !uploads.length) || sending.value || (viaVoice && composerDraft.pending.value)) return false;
  if (uploads.length && !acp) return false;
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
    fail(e);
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
  else {
    if (!messages.value.length) loadingTranscript.value = true;
    void load();
  }
}

async function onKeydown(event: KeyboardEvent) {
  if (opened.value) return;
  if (['ArrowUp', 'PageUp', 'Home', 'ArrowDown', 'PageDown', 'End', ' '].includes(event.key) && event.target instanceof Node && scroller.value?.contains(event.target)) rememberScrollIntent();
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
    fail(e);
  }
}

async function openSubagent(callId: string) {
  if (!harness.value) return;
  activityOpen.value = false;
  subagentTrigger = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  savedSubagentReading = chatReading();
  openedCall.value = callId;
  await nextTick();
  (section.value?.querySelector('[data-testid="subagent-view-back"]') as HTMLElement | null)?.focus({ preventScroll: true });
}

async function closeSubagent() {
  openedCall.value = null;
  await nextTick();
  const saved = savedSubagentReading;
  savedSubagentReading = undefined;
  if (saved) await restoreChatReading(saved, () => !openedCall.value);
  const trigger = subagentTrigger;
  subagentTrigger = null;
  if (trigger?.isConnected && trigger.getClientRects().length) trigger.focus({ preventScroll: true });
  else section.value?.focus({ preventScroll: true });
}

watch([messages, () => feed.value?.hasSelection], ([, selected], [, wasSelected]) => {
  if (selected || wasSelected) {
    if (selected) cancelTabReading();
    latest.measure();
  }
  else if (acp && panelVisible.value && (tabReading.value && !tabReading.value.anchor || !latest.away.value) && !historyPaging.value && !acp.hasNewer.value && !feed.value?.virtualized) void toBottom();
}, { flush: 'post' });

watch(
  () => messages.value.at(-1)?.key,
  (now, before) => {
    if (before && now !== before && !historyPaging.value && !seeking.value) latest.markUnseen();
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
  seekVersion++;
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
        <VTag v-if="harness" class="chip vr-truncate" severity="secondary" rounded :value="t(`workbench.external.harness.${harness}`)" />
        <VTag v-if="session" v-tooltip="session.cwd" class="chip vr-truncate mono" severity="secondary" rounded :value="forwardSlashes(session.cwd)">
          <template #icon><FolderOpen :size="12" /></template>
        </VTag>
        <VTag v-if="session?.branch" class="chip vr-truncate mono" severity="secondary" rounded :value="session.branch">
          <template #icon><GitBranch :size="12" /></template>
        </VTag>
        <VTag v-if="session" v-tooltip="formatDate(session.updated_at)" class="chip vr-truncate" severity="secondary" rounded :value="formatRelative(session.updated_at)" />
        <VTag v-if="session" class="chip vr-truncate" severity="secondary" rounded :value="externalOrigin(session)" data-testid="conversation-origin">
          <template #icon><SquareTerminal :size="12" /></template>
        </VTag>
      </div>
      <div v-if="!savedAntigravityHistory" class="actions">
        <VButton size="small" :disabled="!canContinue" :loading="action.busy.value" data-testid="conversation-continue" @click="continueHere">
          <Play :size="14" />
          {{ t('workbench.external.continue') }}
        </VButton>
        <VButton v-tooltip="command" size="small" severity="secondary" outlined data-testid="conversation-copy" @click="copyCommand">
          <Check v-if="copied" :size="14" />
          <Copy v-else :size="14" />
          {{ copied ? t('workbench.external.copied') : t('workbench.external.copyResume') }}
        </VButton>
        <code class="command mono">{{ command }}</code>
      </div>
      <p v-if="savedAntigravityHistory" class="hint" data-testid="conversation-saved-antigravity-history">{{ t('chat.savedAntigravityHistory') }}</p>
      <p v-else-if="running && session?.in_berth" class="hint" data-testid="conversation-in-terminal">{{ t('workbench.external.liveInTerminal') }}</p>
      <p v-else-if="running" class="warning" role="alert" data-testid="conversation-running-warning"><TriangleAlert :size="14" />{{ t('workbench.external.stillOpen') }}</p>
      <p v-else-if="session && !target" class="hint" data-testid="conversation-no-project">{{ t('workbench.external.noProject') }}</p>
      <p v-else-if="target" class="hint" data-testid="conversation-target">{{ t('workbench.external.continuesIn', { project: target.projectName, branch: target.branch }) }}</p>
      <VMessage v-if="continueError" severity="error" data-testid="conversation-error">{{ continueError }}</VMessage>
    </header>
    <PlanStrip v-show="!opened" :plan="todos" :phases="phases" />
    <div v-if="!opened && hiddenThoughtCount" class="focus-hint" data-testid="chat-focus-hint">
      <span>{{ t('workbench.thoughts.hidden', { count: hiddenThoughtCount }) }}</span>
      <VButton text size="small" severity="secondary" :label="t('workbench.thoughts.show')" data-testid="chat-focus-show" @click="setChatFocusMode(false)" />
    </div>
    <SubagentView v-if="opened && harness" :key="sessionId + '/' + opened.callId" :harness="harness" :session-id="sessionId" :agent="opened" :agent-label="agentLabel" :root="root" :panel-id="panelId" :now="now" :draft-state="childDraft(opened.callId)" @close="closeSubagent" />
    <div v-show="!opened" class="body" :style="column.style.value" data-testid="chat-body">
      <div class="scroll-box">
        <div ref="scroller" class="scroll" data-testid="conversation-scroll" @scroll.passive="onScroll" @pointerdown.passive="onScrollPointerDown" @touchmove.passive="rememberScrollIntent">
          <ChatStates v-if="loading" class="column" state="loading" />
          <ChatStates v-else-if="shownError && !messages.length" class="column" state="error" :message="shownError" :can-show-terminal="!!panelId && !column.phone.value && isAvailable(panelId, 'terminal')" :can-show-agent-log="!!acp && !phone" @retry="retry" @show-terminal="showViewInActivePanel('terminal')" @show-agent-log="agentLogFor = sessionId" />
          <ChatStates v-else-if="!messages.length" class="column" state="empty" />
          <template v-else>
            <VMessage v-if="shownError" class="column history-status" severity="error" role="alert">
              {{ shownError }}
              <VButton size="small" text :label="t('chat.state.retry')" @click="retry" />
            </VMessage>
            <VMessage v-if="seekError" class="column history-status" severity="warn" role="alert">{{ seekError }}</VMessage>
            <div v-if="acp && (acp.hasOlder.value || sawOlder)" class="column history-control" :aria-busy="historyPaging">
              <VButton v-if="acp.hasOlder.value" size="small" severity="secondary" text :label="t('chat.history.older')" :aria-disabled="historyPaging" data-testid="chat-older" @click="loadAdjacent('older', $event)" />
              <span v-else role="status">{{ t('chat.history.oldest') }}</span>
              <span v-if="historyPaging" class="history-sr" role="status">{{ t('chat.history.loading') }}</span>
              <VMessage v-if="acp.pageError.value && !acp.hasNewer.value" severity="error" role="alert">{{ acp.pageError.value }}</VMessage>
            </div>
            <ChatFeed ref="feed" class="column" :blocks="blocks" :render-all="find.open.value && !acp" :stick-to-end="canFollowEnd() && (jumpingToLatest || !!tabReading || !latest.away.value)" :detail-text="acp?.detailText" :detail-focus="detailFocus" @detail-ready="detailReady" :harness="feedHarness" :agent-label="agentLabel" :root="root" :place="place" :panel-id="panelId" :agent-id="agentId" :checkpoint-of="checkpointOf" :rewind-of="rewindOf" :spoken="spoken" :subagent-of="subagentOf" :now="now" :subagents-openable="!!harness" :found="found" :find-thought="findThought" :notes="notes" :working-since="workingSince" :queued="queued" :can-send-now="canSendNow" @restored="loadCheckpoints" :rewind="rewindTo" @open-subagent="openSubagent" @edit-queued="editQueued" @remove-queued="removeQueued" @send-queued-now="sendQueuedNow" />
            <div v-if="acp?.hasNewer.value" class="column history-control">
              <VButton size="small" severity="secondary" text :label="t('chat.history.newer')" :aria-disabled="historyPaging" data-testid="chat-newer" @click="loadAdjacent('newer', $event)" />
              <VMessage v-if="acp.pageError.value" severity="error" role="alert">{{ acp.pageError.value }}</VMessage>
            </div>
          </template>
        </div>
        <JumpToLatest v-if="latest.away.value || acp?.hasNewer.value" :unseen="latest.unseen.value" @jump="jumpToLatest" />
      </div>
      <SubagentGroup v-if="activityCount && !phone" class="column active-tasks" :label="activityLabel" :agents="runningAgents" :activities="activities" :now="now" :openable="!!harness" @open="openSubagent" />
      <FeedbackCard v-if="terminal && request" class="column" :session="terminal" :request="request" :agent-label="agentLabel" :place="place" :questions="acp?.session.value?.caps.questions" :panel-id="panelId" @resolved="noteResolved" />
      <ChatFindBar v-if="find.open.value" ref="findBar" v-model="find.query.value" :index="find.index.value" :total="find.total.value" :searching="find.searching.value" :error="find.error.value" :matching-messages="!!acp" @step="find.step" @close="find.hide" />
      <Teleport v-if="activityTarget && !opened" defer :to="activityTarget">
        <VButton class="activity-count" text severity="secondary" :aria-label="activityLabel + ' ' + activityCount" aria-haspopup="dialog" :aria-expanded="activityOpen" data-testid="session-activity-count" @pointerdown.prevent @click="activityOpen = true">
          <Bot :size="17" />{{ activityCount }}
        </VButton>
        <PhoneSheet v-model="activityOpen" :label="activityLabel" :title="activityLabel" close-testid="session-activity-close">
          <SubagentGroup :agents="runningAgents" :activities="activities" :now="now" :openable="!!harness" sheet @open="openSubagent" />
        </PhoneSheet>
      </Teleport>
      <LinkMenu :root="section" :ops="linkOps" />
      <VMessage v-if="retiredGemini" class="column" severity="info" data-testid="retired-gemini-chat">{{ t('chat.retiredGemini') }}</VMessage>
      <template v-else-if="terminal">
        <ChatComposer ref="composer" :panel-id="opened ? undefined : panelId" :composer-draft="composerDraft" :messages="liveMessages" :suggestion="suggestion" :model-chip="modelChip" :sending="sending" :compacting="compacting" :slash-source="slashSource" @request-commands="acp?.ensureSession()" :stop="turnRunning ? stop : null" :send="submit" :quotes="quotes" :caps="acp?.session.value?.caps ?? null" :options="acp?.session.value?.options ?? []" :mcp="acp?.session.value?.mcp ?? []" :refresh-mcp="refreshMcp" :control-mcp="controlMcp" :worktree-id="agent?.worktree_id ?? null" :context="context" @unquote="(label) => terminal && removePromptQuote(terminal, label)" @option="(id, value) => acp?.setOption(id, value).catch(fail)" />
      </template>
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

<style scoped src="./chat-layout.css"></style>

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

:root:not([data-vr-mobile-gradient='off']) .conversation {
  background: transparent;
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

.active-tasks {
  flex: none;
  max-height: 30%;
  margin-bottom: var(--vr-space-2);
  overflow-y: auto;
}

.activity-count {
  flex: none;
  min-width: var(--vr-size-touch);
  min-height: var(--vr-size-touch);
  gap: var(--vr-space-1);
  padding-inline: var(--vr-space-2);
  border-radius: 999px;
  font-variant-numeric: tabular-nums;
}

.history-control {
  display: grid;
  justify-items: center;
  min-height: var(--vr-row-min);
  margin-block: var(--vr-space-2);
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.history-sr {
  position: absolute;
  width: 1px;
  height: 1px;
  overflow: hidden;
  clip-path: inset(50%);
}

.history-status {
  margin-bottom: var(--vr-space-2);
}

.focus-hint {
  display: flex;
  flex: none;
  align-items: center;
  justify-content: center;
  gap: var(--vr-space-1);
  padding: 2px var(--vr-space-4);
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
  border-bottom: 1px solid var(--vr-color-border);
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

.column-handle:hover {
  background: var(--vr-color-nav-active);
}

.column-handle:focus-visible,
.column-handle[data-dragging] {
  outline: none;
  background: var(--vr-color-accent);
}

</style>
