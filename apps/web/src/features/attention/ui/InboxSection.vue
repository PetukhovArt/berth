<script setup lang="ts">
import { computed, nextTick, onScopeDispose, reactive, shallowRef, useTemplateRef, watch } from 'vue';
import { ArrowDown, Check, ChevronRight, Ellipsis, Hourglass, MessageSquare, RotateCcw, X } from '../../../shared/ui/icons';
import { useIsPhone, VBadge, VButton, VCheckbox, VContextMenu, VIconButton, VMenu, VMessage, VRowButton, vTooltip } from '../../../shared/ui/kit';
import { agentName, allowRequest, answerFeedbackForm, continueAfterLimit, alwaysAllowRequest, ChannelRequestCard, chooseOption, daemonMachineName, denyRequest, describeError, feedbackText, HarnessIcon, isYesNoPermission, offersAlways, openChannel, openQuestionChannel, QuestionForm, restartAgent, StatusIcon, useAction, useHollow, useBerth, useChannelUnread, useOpenQuestions, type OpenQuestion } from '../../../entities/session';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { shortAge } from '../../../shared/lib/shortAge';
import { matchesWords } from '../../../shared/lib/fuzzy';
import { openFromInbox } from '../model/detour';
import { inboxCollapsed, openInboxEntry, useVisibleInboxNext, settleInbox, settleMany, snoozeInbox, snoozeMany, useInbox, type InboxEntry } from '../model/inbox';
import { inboxSelected, inboxSelecting, setInboxSelecting } from '../model/inboxSelection';

const { t, formatTime } = useI18n();
const phone = useIsPhone();
const props = withDefaults(defineProps<{ query?: string; pinned?: boolean; bodyCollapsed?: boolean; standalone?: boolean }>(), { query: '' });
const filtering = computed(() => props.query.trim().length > 0);
const open = computed(() => props.pinned || phone.value || !inboxCollapsed.value || filtering.value);

function toggle() {
  if (!filtering.value) inboxCollapsed.value = !inboxCollapsed.value;
}
const MINUTE = 60_000;
const HOUR = 60 * MINUTE;

const { items, now } = useInbox();
const { unread: channels } = useChannelUnread();
const emit = defineEmits<{ focusSearch: [] }>();
const berth = useBerth();
const hollow = useHollow();
const machine = shallowRef<string | null>(null);
watch(() => phone.value ? null : berth?.readyEpoch.value, async (epoch, _, onCleanup) => {
  if (epoch == null) return;
  let current = true;
  onCleanup(() => { current = false; });
  const name = await daemonMachineName().catch(() => null);
  if (current) machine.value = name;
}, { immediate: true });
const agentRef = (entry: InboxEntry): { Agent: string } | null => (entry.node && 'Agent' in entry.node.ref ? entry.node.ref : null);
const requestOf = (entry: InboxEntry) => {
  if (entry.kind !== 'needs_feedback') return;
  const ref = agentRef(entry);
  return ref ? berth?.feedback.value.get(ref.Agent) : undefined;
};
const hasContext = (entry: InboxEntry) => !phone.value && Boolean(requestOf(entry) || (entry.kind === 'crashed' && agentRef(entry)));
const isApproval = (entry: InboxEntry) => entry.kind === 'needs_feedback' && requestOf(entry)?.kind === 'Permission';
const reason = (entry: InboxEntry) => {
  if (entry.kind === 'needs_feedback') return t(isApproval(entry) ? 'attention.inbox.needsApproval' : 'attention.inbox.needsAnswer');
  if (entry.kind === 'unseen') return t('attention.inbox.newReply');
  if (entry.kind === 'limit' && !resetTime(entry.state.limitUntil)) return t('attention.inbox.limitNoReset');
  if (limitReset(entry)) return t('attention.inbox.limitReset', { time: resetTime(entry.state.limitUntil) });
  return t(`attention.inbox.${entry.kind}`, { time: resetTime(entry.state.limitUntil) });
};
const limitReset = (entry: InboxEntry) => entry.kind === 'limit' && entry.state.limitUntil !== undefined && entry.state.limitUntil <= now.value;
const provider = (entry: InboxEntry) => {
  const agent = entry.node && 'Agent' in entry.node.ref ? berth?.entities.value.agents.get(entry.node.ref.Agent) : null;
  return agent?.acp_provider ?? entry.node?.limitKind ?? entry.state.kind;
};
const shown = computed(() => items.value.filter((entry) => {
  const request = requestOf(entry);
  return matchesWords(props.query, [entry.state.name, entry.place, provider(entry), reason(entry), request?.title, request?.detail].join(' '));
}));
const questions = useOpenQuestions();
const asking = computed(() => new Set(questions.value.map((question) => question.channel)));
const shownChannels = computed(() => channels.value.filter((channel) => phone.value && !asking.value.has(channel.key) && matchesWords(props.query, channel.key)));
const asker = (question: OpenQuestion) => {
  if (question.request.card) return question.channel.slice(question.channel.lastIndexOf('/') + 1);
  return question.message.authorAgent ? agentName(question.message.authorAgent) : question.message.authorName;
};
const questionProvider = (question: OpenQuestion) => {
  const agent = question.message.authorAgent ? berth?.entities.value.agents.get(question.message.authorAgent) : null;
  return agent?.acp_provider ?? agent?.kind;
};
const questionKind = (question: OpenQuestion) => {
  if (question.request.card && question.request.title.startsWith('The merge request of ')) return t('attention.inbox.mergeRequestCard');
  if (question.request.card && (question.request.form || question.request.title.startsWith('Plan for '))) return t('attention.inbox.planCard');
  return t(question.request.kind !== 'question' ? 'attention.inbox.approval' : 'attention.inbox.question');
};
const CARD_HEADLINE = /^(?:Goal|Summary): (.+)$/m;
const questionSummary = (question: OpenQuestion) => {
  if (!question.request.card) return question.request.title;
  const count = question.request.form?.questions.length ?? 0;
  const headline = question.request.issue ?? question.request.detail?.match(CARD_HEADLINE)?.[1] ?? question.request.title;
  return [count ? t('attention.inbox.planQuestions', { count }) : '', headline].filter(Boolean).join(' · ');
};
const shownQuestions = computed(() => questions.value.filter((question) => matchesWords(props.query, [asker(question), question.channel, question.request.title, questionProvider(question), questionKind(question)].join(' '))));
const groups = computed(() => [
  { kind: 'urgent' as const, entries: shown.value.filter((entry) => entry.kind !== 'unseen'), questions: shownQuestions.value, channels: [] },
  { kind: 'unread' as const, entries: shown.value.filter((entry) => entry.kind === 'unseen'), questions: [], channels: shownChannels.value },
].filter(({ entries, questions, channels }) => entries.length || questions.length || channels.length));
const total = computed(() => shown.value.length + shownQuestions.value.length + shownChannels.value.length);
const noMatches = computed(() => filtering.value && total.value === 0 && (items.value.length > 0 || questions.value.length > 0));
const canSelect = computed(() => !phone.value);
const selectableEntries = computed(() => groups.value.flatMap((group) => group.entries));
const selectableKeys = computed(() => selectableEntries.value.map((entry) => entry.key));
const selectedEntries = computed(() => selectableEntries.value.filter((entry) => inboxSelected.value.has(entry.key)));
const allSelected = computed(() => selectableEntries.value.length > 0 && selectedEntries.value.length === selectableEntries.value.length);
const anchorKey = shallowRef<string | null>(null);
const lastShift = shallowRef(false);
const menuOpen = shallowRef(false);
const snoozeMenuOpen = shallowRef(false);
const snoozeMenu = useTemplateRef<InstanceType<typeof VMenu>>('snoozeMenu');
const UNDO_MS = 8000;
const undoState = shallowRef<{ message: string; restore: () => void } | null>(null);
const announcement = shallowRef('');
let undoTimer: ReturnType<typeof setTimeout> | null = null;

function clearUndoTimer() {
  if (undoTimer !== null) {
    clearTimeout(undoTimer);
    undoTimer = null;
  }
}

onScopeDispose(clearUndoTimer);

function announce(text: string) {
  announcement.value = '';
  void nextTick(() => { announcement.value = text; });
}

watch(selectableKeys, (next) => {
  if (inboxSelected.value.size > 0) {
    const allowed = new Set(next);
    const pruned = new Set([...inboxSelected.value].filter((key) => allowed.has(key)));
    if (pruned.size !== inboxSelected.value.size) inboxSelected.value = pruned;
  }
  if (next.length === 0 && inboxSelecting.value) setInboxSelecting(false);
  if (anchorKey.value && !next.includes(anchorKey.value)) anchorKey.value = null;
});

watch(inboxSelecting, (on) => {
  if (!on) anchorKey.value = null;
});

watch(phone, (isPhone) => {
  if (isPhone && inboxSelecting.value) setInboxSelecting(false);
});

function toggleSelection(key: string) {
  if (!canSelect.value) return;
  if (!inboxSelecting.value) inboxSelecting.value = true;
  const next = new Set(inboxSelected.value);
  if (next.has(key)) next.delete(key);
  else next.add(key);
  inboxSelected.value = next;
  anchorKey.value = key;
}

function selectRange(toKey: string) {
  if (!canSelect.value) return;
  const list = selectableKeys.value;
  const from = anchorKey.value ? list.indexOf(anchorKey.value) : -1;
  const to = list.indexOf(toKey);
  if (from === -1 || to === -1) {
    toggleSelection(toKey);
    return;
  }
  if (!inboxSelecting.value) inboxSelecting.value = true;
  const next = new Set(inboxSelected.value);
  const start = Math.min(from, to);
  const end = Math.max(from, to);
  for (let i = start; i <= end; i += 1) {
    const item = list[i];
    if (item !== undefined) next.add(item);
  }
  inboxSelected.value = next;
}

function selectAllVisible() {
  if (!canSelect.value || !selectableKeys.value.length) return;
  inboxSelecting.value = true;
  inboxSelected.value = new Set(selectableKeys.value);
}

function clearSelection() {
  inboxSelected.value = new Set();
  anchorKey.value = null;
}

function onRowClick(event: MouseEvent, entry: InboxEntry) {
  if (canSelect.value && (event.ctrlKey || event.metaKey)) {
    event.preventDefault();
    toggleSelection(entry.key);
    return;
  }
  if (canSelect.value && event.shiftKey) {
    event.preventDefault();
    selectRange(entry.key);
    return;
  }
  if (canSelect.value && inboxSelecting.value) {
    toggleSelection(entry.key);
    return;
  }
  visit(entry.key);
}

function onCheckChange(key: string) {
  if (lastShift.value) {
    lastShift.value = false;
    selectRange(key);
    return;
  }
  toggleSelection(key);
}

function onHitClick(event: MouseEvent, key: string) {
  if (event.target !== event.currentTarget) return;
  if (event.shiftKey) selectRange(key);
  else toggleSelection(key);
}

function isTextEditable(target: EventTarget | null): boolean {
  if (!(target instanceof Element)) return false;
  if (target.closest('textarea, select, [contenteditable="true"], [contenteditable=""]')) return true;
  const input = target.closest('input');
  return input !== null && input.type !== 'checkbox' && input.type !== 'radio';
}

function onSectionKeydown(event: KeyboardEvent) {
  if (!canSelect.value || isTextEditable(event.target)) return;
  if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'a' && selectableKeys.value.length > 0 && open.value && !props.bodyCollapsed) {
    event.preventDefault();
    selectAllVisible();
    return;
  }
  if (event.key === 'Escape' && inboxSelecting.value && !menuOpen.value && !snoozeMenuOpen.value) {
    event.preventDefault();
    const activeKey = document.activeElement?.closest<HTMLElement>('[data-inbox-key]')?.dataset.inboxKey;
    setInboxSelecting(false);
    if (activeKey && keys.value.includes(activeKey)) void nextTick(() => focusKey(activeKey));
  }
}

function nextFocusAfter(removed: ReadonlySet<string>): string | undefined {
  const list = keys.value;
  let firstIndex = list.length;
  for (let i = 0; i < list.length; i += 1) {
    if (removed.has(list[i]!)) {
      firstIndex = i;
      break;
    }
  }
  const remaining = list.filter((key) => !removed.has(key));
  if (!remaining.length) return undefined;
  return remaining[Math.min(firstIndex, remaining.length - 1)];
}

function applyBulk(entries: readonly InboxEntry[], kind: 'settle' | 'snoozeHour' | 'snoozeDay', fromSelection: boolean) {
  if (!entries.length) return;
  const removed = new Set(entries.map((entry) => entry.key));
  const focusTarget = nextFocusAfter(removed);
  const restore = kind === 'settle' ? settleMany(entries) : snoozeMany(entries, kind === 'snoozeHour' ? HOUR : untilTomorrow());
  const message = kind === 'settle'
    ? t('attention.inbox.settledCount', { count: entries.length })
    : t('attention.inbox.snoozedCount', { count: entries.length });
  clearUndoTimer();
  undoState.value = { message, restore };
  undoTimer = setTimeout(() => {
    undoState.value = null;
    undoTimer = null;
  }, UNDO_MS);
  announce(message);
  if (fromSelection) setInboxSelecting(false);
  else if (inboxSelected.value.size > 0) {
    const remaining = new Set([...inboxSelected.value].filter((key) => !removed.has(key)));
    inboxSelected.value = remaining;
  }
  void nextTick(() => focusKey(focusTarget));
}

function undoBulk() {
  const current = undoState.value;
  if (!current) return;
  const previousKeys = new Set(keys.value);
  clearUndoTimer();
  undoState.value = null;
  current.restore();
  announce(t('attention.inbox.undone'));
  void nextTick(() => {
    const restoredKey = keys.value.find((key) => !previousKeys.has(key)) ?? keys.value[0];
    if (restoredKey) focusKey(restoredKey);
    else document.querySelector<HTMLElement>('[data-testid="inbox-select-toggle"]')?.focus({ preventScroll: true });
  });
}

defineExpose({ handleKeydown: onSectionKeydown });

function dismissUndo() {
  clearUndoTimer();
  undoState.value = null;
}

const snoozeMenuItems = computed(() => [
  { key: 'snooze-hour', label: t('attention.inbox.snoozeHour'), testid: 'inbox-bulk-snooze-hour', command: () => applyBulk(selectedEntries.value, 'snoozeHour', true) },
  { key: 'snooze-day', label: t('attention.inbox.snoozeDay'), testid: 'inbox-bulk-snooze-day', command: () => applyBulk(selectedEntries.value, 'snoozeDay', true) },
]);

function toggleSnoozeMenu(event: Event) {
  snoozeMenu.value?.toggle(event);
}
const root = useTemplateRef<HTMLElement>('root');
const cursor = shallowRef('');
const opened = shallowRef('');
const questionKey = (q: OpenQuestion) => `q:${q.personal}:${q.channel}:${q.message.seq}`;
const channelKey = (key: string) => `c:${key}`;
const queue = computed(() => groups.value.flatMap(({ entries, questions, channels }) => [
  ...entries.map((entry) => ({ key: entry.key, run: () => openInboxEntry(entry) })),
  ...questions.map((q) => ({ key: questionKey(q), run: () => openFromInbox(() => openQuestionChannel(q)) })),
  ...channels.map((c) => ({ key: channelKey(c.key), run: () => openFromInbox(() => openChannel(c.key)) })),
]));
const keys = computed(() => queue.value.map(({ key }) => key));
const tabKey = computed(() => keys.value.includes(cursor.value) ? cursor.value : keys.value[0]);
function focusKey(key?: string) {
  if (!key) { emit('focusSearch'); return; }
  cursor.value = key;
  root.value?.querySelector<HTMLElement>(`[data-inbox-key="${CSS.escape(key)}"] .row`)?.focus();
}
function visit(key: string) {
  opened.value = key;
  cursor.value = key;
  queue.value.find((row) => row.key === key)?.run();
}
function nextItem() {
  const list = keys.value;
  if (!open.value || props.bodyCollapsed || !list.length) return false;
  const key = list[(list.indexOf(opened.value) + 1) % list.length];
  if (!key) return false;
  visit(key);
  return true;
}
useVisibleInboxNext(nextItem);
function move(event: KeyboardEvent) {
  const row = event.target instanceof Element && event.target.closest<HTMLElement>('.row');
  if (!row) return;
  const list = keys.value;
  const at = list.indexOf(row.closest<HTMLElement>('[data-inbox-key]')?.dataset.inboxKey ?? '');
  const i = event.key === 'Home' ? 0 : event.key === 'End' ? list.length - 1 : event.key === 'ArrowDown' ? at + 1 : event.key === 'ArrowUp' ? at - 1 : null;
  if (i === null) return;
  event.preventDefault();
  focusKey(list[Math.max(0, Math.min(i, list.length - 1))]);
}
watch(keys, async (next, old) => {
  const active = document.activeElement?.closest<HTMLElement>('[data-inbox-key]');
  if (!active || !root.value?.contains(active)) return;
  const key = active.dataset.inboxKey ?? '';
  if (next.includes(key)) return;
  await nextTick();
  focusKey(next[Math.min(old.indexOf(key), next.length - 1)]);
});
const asOf = computed(() => {
  const at = berth?.lastConnectedAt.value;
  return hollow.value && at ? t('attention.inbox.asOf', { time: formatTime(at) }) : '';
});
type Answer = { state: 'sending' | 'sent' } | { state: 'failed'; error: string };
const answers = reactive(new Map<string, Answer>());
const answerKeyOf = (entry: InboxEntry) => {
  const request = requestOf(entry);
  return JSON.stringify([entry.key, request?.request_id || [request?.title, request?.detail, request?.options]]);
};
const answerOf = (entry: InboxEntry) => answers.get(answerKeyOf(entry));
const answerError = (entry: InboxEntry) => {
  const answer = answerOf(entry);
  return answer?.state === 'failed' ? answer.error : '';
};
const isAnswering = (entry: InboxEntry) => answerOf(entry)?.state === 'sending';
const answerBlocked = (entry: InboxEntry) => !!hollow.value || isAnswering(entry);
watch(() => items.value.filter(requestOf).map(answerKeyOf), (keys) => {
  for (const key of answers.keys()) {
    if (!keys.includes(key)) answers.delete(key);
  }
});

async function act(entry: InboxEntry, run: (ref: { Agent: string }, requestId?: string) => Promise<void>) {
  const ref = agentRef(entry);
  const request = requestOf(entry);
  if (!ref || !request || answerBlocked(entry) || answerOf(entry)?.state === 'sent') return;
  const key = answerKeyOf(entry);
  answers.set(key, { state: 'sending' });
  try {
    await run(ref, request.request_id);
    if (answers.has(key)) {
      if (request.form) answers.set(key, { state: 'sent' });
      else answers.delete(key);
    }
  } catch (error) {
    if (answers.has(key)) answers.set(key, { state: 'failed', error: describeError(error) });
  }
}
const yesNo = (entry: InboxEntry) => {
  const request = requestOf(entry);
  return request ? isYesNoPermission(request) : false;
};
const always = (entry: InboxEntry) => {
  const request = requestOf(entry);
  return request ? offersAlways(request) : false;
};
const alwaysOption = (entry: InboxEntry, option: string) => isApproval(entry) && /^always allow$/i.test(option.trim());
const showsAlways = (entry: InboxEntry) => always(entry) || requestOf(entry)?.options.some((option) => alwaysOption(entry, option));
const optionLabel = (entry: InboxEntry, option: string) => {
  if (!isApproval(entry)) return option;
  if (alwaysOption(entry, option)) return t('feedback.always');
  if (/^allow(?: once)?$/i.test(option.trim())) return t('feedback.allow');
  if (/^(?:deny|reject)(?: once)?$/i.test(option.trim())) return t('feedback.deny');
  return option;
};
const resuming = useAction();
const resumeFailed = shallowRef<string | null>(null);

async function resume(entry: InboxEntry) {
  const ref = agentRef(entry);
  if (!ref) return;
  resumeFailed.value = entry.key;
  if (await resuming.run(() => restartAgent(ref.Agent))) resumeFailed.value = null;
}
const continuing = useAction();
const continueFailed = shallowRef<string | null>(null);

async function continueNow(entry: InboxEntry) {
  const ref = agentRef(entry);
  if (!ref) return;
  continueFailed.value = entry.key;
  if (await continuing.run(() => continueAfterLimit(ref.Agent))) continueFailed.value = null;
}
const menu = useTemplateRef<InstanceType<typeof VContextMenu>>('menu');
const target = shallowRef<InboxEntry | null>(null);

function markTarget(mark: (entry: InboxEntry) => void) {
  const entry = target.value;
  if (!entry) return;
  const index = keys.value.indexOf(entry.key);
  if (keys.value.length === 1) emit('focusSearch');
  mark(entry);
  void nextTick(() => focusKey(keys.value[Math.min(index, keys.value.length - 1)]));
}

function rowMenu(event: KeyboardEvent, entry: InboxEntry) {
  if (event.key !== 'ContextMenu' && !(event.shiftKey && event.key === 'F10')) return;
  event.preventDefault();
  const box = (event.currentTarget as HTMLElement).getBoundingClientRect();
  showMenu(new MouseEvent('contextmenu', { clientX: box.left + 10, clientY: box.bottom }), entry);
}

function menuClosed() {
  menuOpen.value = false;
  const key = target.value?.key;
  if (key && keys.value.includes(key)) void nextTick(() => focusKey(key));
}

const menuItems = computed(() => [
  { key: 'snooze-hour', label: t('attention.inbox.snoozeHour'), command: () => markTarget((entry) => snoozeInbox(entry, HOUR)) },
  { key: 'snooze-day', label: t('attention.inbox.snoozeDay'), command: () => markTarget((entry) => snoozeInbox(entry, untilTomorrow())) },
  { key: 'settle', label: t('attention.inbox.settle'), command: () => markTarget(settleInbox) },
]);

function untilTomorrow(): number {
  const morning = new Date();
  morning.setDate(morning.getDate() + 1);
  morning.setHours(9, 0, 0, 0);
  return morning.getTime() - Date.now();
}

function age(since: number | null): string {
  return since === null ? '' : shortAge(now.value, since);
}

function resetTime(until: number | undefined): string {
  return until ? formatTime(until) : '';
}

function showMenu(event: MouseEvent, entry: InboxEntry) {
  target.value = entry;
  menuOpen.value = true;
  menu.value?.show(event);
}
</script>

<template>
  <section v-if="standalone || total > 0 || noMatches || undoState" ref="root" class="inbox" :class="{ 'pinned-inbox': pinned }" data-testid="inbox" @keydown="onSectionKeydown">
    <span class="sr-only" role="status" aria-live="polite" data-testid="inbox-live">{{ announcement }}</span>
    <div v-if="!standalone || asOf" class="head vr-wide-only">
      <div v-if="pinned" v-show="!standalone" class="toggle pinned">
        <span class="title">{{ t('attention.inbox.title') }}</span>
        <VBadge v-if="total" class="count" severity="secondary" size="small" :value="total" :max="999" data-testid="inbox-count" />
      </div>
      <VButton v-else class="toggle" text severity="secondary" size="small" :aria-expanded="open" :aria-disabled="filtering" data-testid="inbox-toggle" @click="toggle">
        <ChevronRight :size="14" class="chevron vr-chevron" />
        <span class="title">{{ t('attention.inbox.title') }}</span>
        <VBadge v-if="total" class="count" severity="secondary" size="small" :value="open ? total : t('attention.inbox.needYou', { count: total })" :max="999" data-testid="inbox-count" />
      </VButton>
      <VIconButton v-if="!standalone && pinned && total && !bodyCollapsed" :label="t('attention.inbox.next')" data-testid="inbox-next" @click="nextItem"><template #icon><ArrowDown :size="14" /></template></VIconButton>
      <span v-if="asOf" class="as-of" data-testid="inbox-as-of">{{ asOf }}</span>
    </div>
    <Transition name="inbox-bar" mode="out-in">
      <div v-if="canSelect && selectedEntries.length > 0 && open && !bodyCollapsed" key="bulk" class="bulk-bar" role="toolbar" :aria-label="t('attention.inbox.actions')" data-testid="inbox-bulk-bar">
        <div class="bulk-meta">
          <span class="bulk-count" data-testid="inbox-selected-count">{{ t('attention.inbox.selectedCount', { count: selectedEntries.length }) }}</span>
          <div class="bulk-links">
            <VButton v-if="!allSelected" text size="small" severity="secondary" class="bulk-link" :label="t('attention.inbox.selectAll')" data-testid="inbox-select-all" @click="selectAllVisible" />
            <VButton text size="small" severity="secondary" class="bulk-link" :label="t('attention.inbox.clearSelection')" data-testid="inbox-clear-selection" @click="clearSelection" />
          </div>
        </div>
        <div class="bulk-actions">
          <VButton size="small" :label="t('attention.inbox.settle')" data-testid="inbox-bulk-settle" @click="applyBulk(selectedEntries, 'settle', true)">
            <template #icon><Check :size="14" /></template>
          </VButton>
          <VButton size="small" severity="secondary" :label="t('attention.inbox.snooze')" aria-haspopup="menu" :aria-expanded="snoozeMenuOpen" data-testid="inbox-bulk-snooze" @click="toggleSnoozeMenu">
            <template #icon><Hourglass :size="14" /></template>
          </VButton>
        </div>
      </div>
      <div v-else-if="undoState" key="undo" class="undo-bar" data-testid="inbox-undo-bar">
        <span class="undo-text">{{ undoState.message }}</span>
        <VButton text size="small" class="undo-action" :label="t('attention.inbox.undo')" data-testid="inbox-undo" @click="undoBulk">
          <template #icon><RotateCcw :size="13" /></template>
        </VButton>
        <VIconButton class="undo-close" :label="t('attention.dismiss')" @click="dismissUndo">
          <template #icon><X :size="13" /></template>
        </VIconButton>
      </div>
    </Transition>
    <p v-if="standalone && !total && !noMatches" class="calm" role="status" data-testid="inbox-empty">{{ t('attention.inbox.nothing') }}</p>
    <p v-else-if="open && !bodyCollapsed && noMatches" class="calm" data-testid="inbox-empty">{{ t('attention.inbox.noMatches') }}</p>
    <div v-if="open && !bodyCollapsed && total" class="items" data-testid="inbox-items" @keydown="move">
      <div v-for="group in groups" :key="group.kind" class="group" :data-testid="`inbox-${group.kind}`">
      <div class="group-head">
        <h3 class="group-heading">{{ t(`attention.inbox.${group.kind}`) }}</h3>
        <VButton
          v-if="canSelect && group.kind === 'unread' && group.entries.length > 0"
          text
          size="small"
          severity="secondary"
          class="settle-all"
          :label="t('attention.inbox.settleAll')"
          data-testid="inbox-settle-all"
          @click="applyBulk(group.entries, 'settle', false)"
        />
      </div>
      <div
        v-for="entry in group.entries"
        :key="entry.key"
        :data-inbox-key="entry.key"
        class="item vr-reveal-host"
        :class="{ selecting: canSelect && inboxSelecting }"
        :data-selected="canSelect && inboxSelected.has(entry.key) ? 'true' : undefined"
        data-testid="inbox-item"
        :data-kind="entry.kind"
        :data-hollow="!!hollow"
        :data-session-id="entry.node?.id"
      >
        <span
          v-if="canSelect && inboxSelecting"
          class="select-hit"
          @mousedown.capture="lastShift = $event.shiftKey"
          @click.stop="onHitClick($event, entry.key)"
        >
          <VCheckbox
            :model-value="inboxSelected.has(entry.key)"
            :aria-label="entry.state.name"
            data-testid="inbox-item-checkbox"
            @update:model-value="onCheckChange(entry.key)"
          />
        </span>
        <VRowButton v-tooltip="{ value: [entry.state.name, entry.place].filter(Boolean).join(' · '), showDelay: 1000 }" class="row" align="start" :tabindex="tabKey === entry.key ? 0 : -1" :aria-selected="canSelect && inboxSelecting ? inboxSelected.has(entry.key) : undefined" @focus="cursor = entry.key" @click="onRowClick($event, entry)" @contextmenu.prevent="showMenu($event, entry)" @keydown="rowMenu($event, entry)">
          <template #leading>
            <HarnessIcon v-if="provider(entry)" class="status-lead" :harness="provider(entry)!" :size="phone ? 16 : 14" />
            <StatusIcon v-else class="status-lead" :status="entry.state.status" :unseen="entry.state.unseen" />
          </template>
          <span class="body">
            <span class="line">
              <span class="name"><span v-if="hasContext(entry)" class="context-label">{{ t('attention.inbox.agent') }} </span><span data-testid="inbox-item-title">{{ entry.state.name }}</span></span>
              <span class="age">{{ age(entry.since) }}</span>
            </span>
            <span v-if="phone && !hasContext(entry)" class="meta-line vr-truncate">
              <span v-if="entry.kind !== 'unseen'" class="kind">{{ reason(entry) }}</span>
              <template v-if="entry.kind !== 'unseen' && entry.place"> · </template>
              <span v-if="entry.place" class="place-inline">{{ entry.place }}</span>
              <span v-else-if="entry.kind === 'unseen'" class="kind">{{ reason(entry) }}</span>
            </span>
            <template v-else>
              <span class="reason vr-truncate"><span class="kind">{{ reason(entry) }}</span></span>
              <span v-if="entry.place && !hasContext(entry)" class="place">{{ entry.place }}</span>
            </template>
          </span>
        </VRowButton>
        <div v-if="hasContext(entry)" class="card context" @click.stop>
          <dl>
            <dt>{{ t('attention.inbox.project') }}</dt><dd>{{ entry.place || t('attention.inbox.unknown') }}</dd>
            <dt>{{ t('attention.inbox.machine') }}</dt><dd>{{ machine || t('attention.inbox.unknown') }}</dd>
          </dl>
        </div>
        <div v-if="requestOf(entry)" class="card" data-testid="inbox-request" @click.stop>
          <p class="request-text">{{ feedbackText(requestOf(entry)!) }}</p>
          <code v-if="requestOf(entry)?.detail" class="detail">{{ requestOf(entry)?.detail }}</code>
          <QuestionForm
            v-if="requestOf(entry)?.form"
            :key="answerKeyOf(entry)"
            :form="requestOf(entry)!.form!"
            typed
            :shortcuts="false"
            :locked="answerBlocked(entry) || answerOf(entry)?.state === 'sent'"
            :sending="isAnswering(entry)"
            :sent="answerOf(entry)?.state === 'sent'"
            @submit="answers => act(entry, (ref, requestId) => answerFeedbackForm(ref.Agent, answers, requestId))"
          />
          <template v-else>
          <p v-if="showsAlways(entry)" class="request-text always-scope" :id="`inbox-always-${entry.key}`">{{ t('attention.inbox.alwaysScope') }}</p>
          <div class="actions">
            <template v-if="yesNo(entry)">
              <VButton class="action" :size="phone ? undefined : 'small'" :label="t('feedback.allow')" :disabled="answerBlocked(entry)" data-testid="inbox-allow" @click="act(entry, allowRequest)" />
              <VButton class="action" :size="phone ? undefined : 'small'" severity="secondary" :label="t('feedback.deny')" :disabled="answerBlocked(entry)" data-testid="inbox-deny" @click="act(entry, denyRequest)" />
              <VButton v-if="always(entry)" class="action" :size="phone ? undefined : 'small'" severity="secondary" :label="t('feedback.always')" :aria-describedby="`inbox-always-${entry.key}`" :disabled="answerBlocked(entry)" data-testid="inbox-always" @click="act(entry, alwaysAllowRequest)" />
            </template>
            <VButton v-for="(option, index) in requestOf(entry)?.options" v-else :key="index" class="action" :size="phone ? undefined : 'small'" :severity="index === 0 ? undefined : 'secondary'" :label="optionLabel(entry, option)" :aria-describedby="alwaysOption(entry, option) ? `inbox-always-${entry.key}` : undefined" :disabled="answerBlocked(entry)" data-testid="inbox-option" @click="act(entry, (ref, requestId) => chooseOption(ref, index, requestId))" />
          </div>
          </template>
          <VMessage v-if="answerError(entry)" severity="error" role="alert" data-testid="inbox-answer-error">{{ t('attention.inbox.answerFailed') }} {{ answerError(entry) }}</VMessage>
        </div>
        <div v-else-if="entry.kind === 'crashed' && agentRef(entry)" class="card" data-testid="inbox-crashed" @click.stop>
          <code class="detail" data-testid="inbox-crashed-detail">{{ t('attention.inbox.crashedDetail') }}</code>
          <div class="actions">
            <VButton v-tooltip="t('attention.inbox.resumeTitle')" class="action" :size="phone ? undefined : 'small'" :label="t('attention.inbox.resume')" :disabled="!!hollow || resuming.busy.value" data-testid="inbox-resume" @click="resume(entry)" />
            <VButton v-if="phone" class="action" severity="secondary" :label="t('attention.inbox.open')" data-testid="inbox-open" @click="visit(entry.key)" />
          </div>
          <VMessage v-if="resumeFailed === entry.key && resuming.error.value" severity="error" data-testid="inbox-resume-error">{{ resuming.error.value }}</VMessage>
        </div>
        <div v-else-if="limitReset(entry) && agentRef(entry)" class="card" data-testid="inbox-limit-reset" @click.stop>
          <div class="actions">
            <VButton v-tooltip="t('attention.inbox.continueNowTitle')" :class="{ action: phone }" :size="phone ? undefined : 'small'" :severity="phone ? undefined : 'secondary'" :text="!phone" :label="t('attention.inbox.continueNow')" :disabled="continuing.busy.value" data-testid="inbox-continue-now" @click="continueNow(entry)" />
          </div>
          <VMessage v-if="continueFailed === entry.key && continuing.error.value" severity="error" data-testid="inbox-continue-error">{{ continuing.error.value }}</VMessage>
        </div>
        <VIconButton class="more vr-reveal" :tabindex="phone ? 0 : -1" :label="t('attention.inbox.actions')" aria-haspopup="menu" data-testid="inbox-menu" @click="showMenu($event, entry)">
          <template #icon><Ellipsis :size="14" /></template>
        </VIconButton>
      </div>
      <div v-for="question in group.questions" :key="questionKey(question)" :data-inbox-key="questionKey(question)" class="item" data-testid="inbox-question" data-kind="question">
        <VRowButton v-tooltip="question.channel" class="row" align="start" :tabindex="tabKey === questionKey(question) ? 0 : -1" @focus="cursor = questionKey(question)" @click="visit(questionKey(question))">
          <template #leading><HarnessIcon v-if="questionProvider(question)" :harness="questionProvider(question)!" :size="phone ? 16 : 14" /><MessageSquare v-else :size="phone ? 16 : 14" class="channel-icon" /></template>
          <span class="body">
            <span class="line">
              <span class="name">{{ asker(question) }}</span>
              <span class="age">{{ age(question.message.createdAt) }}</span>
            </span>
            <span class="reason vr-truncate"><span class="kind">{{ questionKind(question) }}</span> · {{ questionSummary(question) }}</span>
          </span>
        </VRowButton>
        <ChannelRequestCard v-if="!phone && question.request.form" class="inline-request" :channel="question.channel" :message="question.message" :request="question.request" :settled="null" :own="true" />
      </div>
      <div v-for="channel in group.channels" :key="channel.key" :data-inbox-key="channelKey(channel.key)" class="item" data-testid="inbox-channel" data-kind="channel">
        <VRowButton v-tooltip="channel.key" class="row" align="start" :tabindex="tabKey === channelKey(channel.key) ? 0 : -1" @focus="cursor = channelKey(channel.key)" @click="visit(channelKey(channel.key))">
          <template #leading><MessageSquare :size="phone ? 16 : 14" class="channel-icon" /></template>
          <span class="body">
            <span class="line">
              <span class="name"># {{ channel.key }}</span>
            </span>
            <span class="reason vr-truncate">{{ t('attention.inbox.channelUnread', { count: channel.unread }) }}</span>
          </span>
        </VRowButton>
      </div>
      </div>
    </div>
    <VContextMenu ref="menu" :model="menuItems" @show="menuOpen = true" @hide="menuClosed">
      <template #item="{ item, props: itemProps }">
        <a v-bind="itemProps.action" :data-testid="`inbox-menu-${item.key}`">{{ item.label }}</a>
      </template>
    </VContextMenu>
    <VMenu ref="snoozeMenu" :model="snoozeMenuItems" :label="t('attention.inbox.snooze')" @show="snoozeMenuOpen = true" @hide="snoozeMenuOpen = false" />
  </section>
</template>

<style scoped>
.inbox {
  display: flex;
  flex-direction: column;
  min-height: 0;
  max-height: 40dvh;
  margin-bottom: var(--vr-space-2);
}

.inbox.pinned-inbox {
  container: sidebar-inbox / inline-size;
  max-height: none;
  padding-bottom: var(--vr-space-1);
  margin-bottom: 0;
}
.pinned-inbox .items { flex: none; overflow: visible; }

.head {
  display: flex;
  flex: none;
  align-items: center;
  gap: var(--vr-space-2);
  height: 28px;
  font-size: var(--vr-font-size-xs);
  font-weight: 500;
  color: var(--vr-color-text-muted);
}

.toggle {
  flex: 1;
  justify-content: flex-start;
  gap: var(--vr-space-2);
  min-width: 0;
  height: 28px;
  padding: 0 4px 0 6px;
  text-align: left;
}

.toggle.pinned {
  display: flex;
  align-items: center;
}

.toggle[aria-disabled='true'] {
  cursor: default;
}

.toggle .chevron {
  flex: none;
  width: 10px;
  height: 10px;
  color: var(--vr-color-text-subtle);
}

.items {
  flex: 1;
  min-height: 0;
  overflow-x: hidden;
  overflow-y: auto;
}

.group + .group {
  margin-block-start: var(--vr-space-2);
  border-block-start: 1px solid var(--vr-color-border);
}

.group-head {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 0 var(--vr-space-2);
  padding-inline-end: var(--vr-space-1);
}

.group-heading {
  margin: 0;
  min-width: 0;
  padding: var(--vr-space-2);
  font-size: var(--vr-font-size-xs);
  font-weight: 600;
  color: var(--vr-color-text-muted);
}

.settle-all {
  flex: none;
  font-size: var(--vr-font-size-xs);
  padding: 2px var(--vr-space-2);
  margin-inline-start: auto;
}

.sr-only {
  position: absolute;
  width: 1px;
  height: 1px;
  padding: 0;
  margin: -1px;
  overflow: hidden;
  clip-path: inset(50%);
  white-space: nowrap;
  border: 0;
}

.bulk-bar,
.undo-bar {
  position: sticky;
  top: 0;
  z-index: 3;
  display: flex;
  flex: none;
  gap: var(--vr-space-2);
  margin: 0 0 var(--vr-space-1);
  padding: var(--vr-space-2);
  background: var(--vr-color-surface-raised);
  border: 1px solid var(--vr-color-border);
  border-top: 0;
  border-radius: 0 0 var(--vr-radius-md) var(--vr-radius-md);
  box-shadow: 0 -6px 0 var(--vr-color-surface), var(--vr-shadow-card);
}

.bulk-bar {
  flex-direction: column;
}

.bulk-meta {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--vr-space-1) var(--vr-space-2);
  min-width: 0;
}

.bulk-count {
  font-size: var(--vr-font-size-xs);
  font-weight: 600;
  color: var(--vr-color-text);
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
}

.bulk-links {
  display: inline-flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-1);
  flex: 0 1 auto;
  min-width: 0;
}

.bulk-link {
  padding: 2px var(--vr-space-1);
  font-size: var(--vr-font-size-xs);
}

.bulk-actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-2);
}

.undo-bar {
  align-items: center;
  justify-content: space-between;
  padding: var(--vr-space-1) var(--vr-space-1) var(--vr-space-1) var(--vr-space-2);
}

.undo-text {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: var(--vr-font-size-xs);
  font-weight: 500;
  color: var(--vr-color-text);
}

.undo-action {
  flex: none;
  padding: 2px var(--vr-space-2);
  font-size: var(--vr-font-size-xs);
}

.undo-close {
  flex: none;
}

.inbox-bar-enter-active {
  transition: opacity var(--vr-motion-base) var(--vr-motion-ease-standard), transform var(--vr-motion-base) var(--vr-motion-ease-standard);
}

.inbox-bar-leave-active {
  transition: opacity var(--vr-motion-fast) var(--vr-motion-ease-accelerate), transform var(--vr-motion-fast) var(--vr-motion-ease-accelerate);
}

.inbox-bar-enter-from,
.inbox-bar-leave-to {
  opacity: 0;
  transform: translateY(-4px);
}

.item {
  position: relative;
}

.item.selecting {
  display: grid;
  grid-template-columns: 28px minmax(0, 1fr);
  align-items: start;
  border-radius: var(--vr-radius-md);
}

.item.selecting[data-selected='true'] {
  background: var(--vr-color-nav-active);
}

.item.selecting > .select-hit {
  grid-column: 1;
  grid-row: 1;
  display: flex;
  align-items: center;
  justify-content: center;
  min-width: 28px;
  min-height: 28px;
  margin-top: 2px;
  cursor: pointer;
}

.item.selecting > .row {
  grid-column: 2;
  grid-row: 1;
  padding-inline-start: var(--vr-space-1);
}

.item.selecting > .card,
.item.selecting > .inline-request {
  grid-column: 2;
  padding-inline-start: var(--vr-space-1);
}

.item.selecting > .more {
  display: none;
}

@media (pointer: coarse) {
  .item.selecting {
    grid-template-columns: var(--vr-size-touch) minmax(0, 1fr);
  }

  .item.selecting > .select-hit {
    min-width: var(--vr-size-touch);
    min-height: var(--vr-size-touch);
    margin-top: 0;
  }
}

.channel-icon {
  flex: none;
  margin-top: 3px;
  color: var(--vr-color-text-muted);
}

.status-lead {
  margin-top: 2px;
}

.body {
  display: flex;
  flex-direction: column;
  min-width: 0;
}

.line {
  display: flex;
  gap: var(--vr-space-2);
  justify-content: space-between;
}

.name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.context-label {
  margin-inline-end: 0.35em;
}

.pinned-inbox .name,
.pinned-inbox .reason {
  display: -webkit-box;
  overflow-wrap: anywhere;
  white-space: normal;
  -webkit-box-orient: vertical;
  -webkit-line-clamp: 2;
}

.place { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: var(--vr-font-size-xs); color: var(--vr-color-text-muted); }

.age {
  flex: none;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.reason {
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

@container sidebar-inbox (max-width: 195px) {
  .pinned-inbox .body {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    grid-template-areas: 'title title' 'reason age' 'place place';
    column-gap: var(--vr-space-2);
  }

  .pinned-inbox .line { display: contents; }
  .pinned-inbox .name { grid-area: title; min-width: 0; }
  .pinned-inbox .reason { grid-area: reason; min-width: 0; }
  .pinned-inbox .age { grid-area: age; align-self: end; }
  .pinned-inbox .place {
    grid-area: place;
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    white-space: normal;
    overflow-wrap: anywhere;
  }
}

.item[data-kind='needs_feedback'] .kind,
.item[data-kind='question'] .kind,
.item[data-kind='question'] .channel-icon {
  color: var(--vr-status-feedback);
}

.item[data-kind='limit'] .kind {
  color: var(--vr-status-limit);
}

.item[data-kind='crashed'] .kind {
  color: var(--vr-status-crashed);
}

.item[data-hollow='true'] .kind {
  color: var(--vr-status-idle);
}

.as-of {
  flex: none;
  font-size: var(--vr-font-size-2xs);
  font-weight: 400;
  color: var(--vr-color-text-subtle);
}

.calm {
  margin: 0;
  padding: 2px var(--vr-space-4) var(--vr-space-2);
  font-size: var(--vr-font-size-xs);
  font-weight: 400;
  color: var(--vr-color-text-subtle);
}

.more {
  position: absolute;
  top: 4px;
  right: var(--vr-space-1);
  width: 22px;
  height: 20px;
}

.item:hover .age,
.item:focus-within .age {
  visibility: hidden;
}

.card {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
  padding: 0 var(--vr-space-2) var(--vr-space-2) 26px;
}

.context dl {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr);
  gap: var(--vr-space-1) var(--vr-space-2);
  margin: 0;
  font-size: var(--vr-font-size-xs);
}

.context dt,
.context-label,
.always-scope {
  color: var(--vr-color-text-muted);
}

.context dd,
.request-text {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  overflow-wrap: anywhere;
}

.detail {
  max-height: min(30dvh, 10em);
  padding: 6px 8px;
  overflow-x: hidden;
  overflow-y: auto;
  overflow-wrap: anywhere;
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-xs);
  white-space: pre-wrap;
  background: var(--vr-color-surface-sunken);
  border-radius: var(--vr-radius-md);
}

.inline-request :deep(.detail) {
  max-height: min(30dvh, 10em);
  overflow-y: auto;
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--vr-space-2);
}

:root[data-vr-viewport='phone'] .action {
  flex: 0 1 auto;
  min-width: 5.5em;
  min-height: var(--vr-size-touch);
}

:root[data-vr-viewport='phone'] .group + .group {
  margin-block-start: var(--vr-space-2);
  border-block-start: 0;
}

:root[data-vr-viewport='phone'] .group-heading {
  padding: var(--vr-space-2) var(--vr-space-2) var(--vr-space-1);
  font-size: var(--vr-font-size-xs);
  font-weight: 500;
  color: var(--vr-color-text-muted);
}

:root[data-vr-viewport='phone'] .item {
  display: block;
  margin-bottom: 0;
  background: transparent;
  border: 0;
  border-radius: var(--vr-radius-2xl);
}

:root[data-vr-viewport='phone'] .item:has(.card) {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  align-items: end;
  margin-block: var(--vr-space-1) var(--vr-space-2);
  background: color-mix(in srgb, var(--vr-color-text) 5%, transparent);
  border: 1px solid color-mix(in srgb, var(--vr-color-text) 10%, transparent);
  border-radius: var(--vr-radius-2xl);
}

:root[data-vr-viewport='phone'] .item:has(.card)[data-kind='needs_feedback'],
:root[data-vr-viewport='phone'] .item:has(.card)[data-kind='question'] {
  border-color: color-mix(in srgb, var(--vr-status-feedback) 55%, transparent);
}

:root[data-vr-viewport='phone'] .item > .row {
  gap: var(--vr-space-2);
  min-height: var(--vr-size-touch);
  padding-block: var(--vr-space-2);
  padding-inline: var(--vr-space-2);
  border-radius: var(--vr-radius-2xl);
}

:root[data-vr-viewport='phone'] .item:not(:has(.card)):has(> .more) > .row {
  align-items: center;
  padding-inline-end: 44px;
}

:root[data-vr-viewport='phone'] .item:not(:has(.card)) .status-lead,
:root[data-vr-viewport='phone'] .item:not(:has(.card)) .channel-icon {
  margin-top: 0;
}

:root[data-vr-viewport='phone'] .item .body {
  gap: 2px;
}

:root[data-vr-viewport='phone'] .item .line {
  align-items: baseline;
}

:root[data-vr-viewport='phone'] .item .name {
  font-size: var(--vr-font-size-label);
  font-weight: 500;
  line-height: 1.3;
}

:root[data-vr-viewport='phone'] .item .age {
  font-size: var(--vr-font-size-xs);
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
  color: var(--vr-color-text-muted);
}

:root[data-vr-viewport='phone'] .item .meta-line,
:root[data-vr-viewport='phone'] .item .reason {
  font-size: var(--vr-font-size-xs);
  line-height: 1.3;
  color: var(--vr-color-text-muted);
}

:root[data-vr-viewport='phone'] .item:has(.card) > .row {
  grid-column: 1 / -1;
  grid-row: 1;
}

:root[data-vr-viewport='phone'] .item:has(.card) > .card {
  grid-column: 1;
  grid-row: 2;
}

:root[data-vr-viewport='phone'] .item:not(:has(.card)) > .more {
  position: absolute;
  top: 50%;
  inset-inline-end: 0;
  transform: translateY(-50%);
  width: var(--vr-size-touch);
  height: var(--vr-size-touch);
  margin: 0;
  color: var(--vr-color-text-muted);
  opacity: 1;
}

:root[data-vr-viewport='phone'] .item:has(.card) > .more {
  position: static;
  grid-column: 2;
  grid-row: 2;
  width: var(--vr-size-touch);
  height: var(--vr-size-touch);
  margin: 0 var(--vr-space-1) var(--vr-space-1) 0;
  color: var(--vr-color-text-muted);
  opacity: 1;
}

:root[data-vr-viewport='phone'] .item:hover .age,
:root[data-vr-viewport='phone'] .item:focus-within .age {
  visibility: visible;
}

:root[data-vr-viewport='phone'] .inbox {
  max-height: none;
}

:root[data-vr-viewport='phone'] .items {
  overflow: visible;
}

</style>
