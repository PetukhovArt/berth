<script setup lang="ts">
import type { InboxDraft } from '../../../features/attention';
import { computed, nextTick, onBeforeUnmount, onDeactivated, shallowRef, useId, useTemplateRef, watch } from 'vue';
import { isDesktop } from '../../../bridge';
import { SubscriptionLimitChip } from '../../../entities/subscription-limits';
import { ArrowUp, ChevronDown, Ellipsis, Mic, Paperclip, Radio, Square, X } from '../../../shared/ui/icons';
import { VButton, VMenu, VTextarea, useIsPhone, vTooltip } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import type { PlainKey } from '../../../shared/lib/i18n/translate';
import { shortcutLabel } from '../../../shared/lib/commands/keymap';
import { speechLang, useHoldToTalk, type HoldToTalkIssue } from '../../../shared/lib/dictation';
import { cancelVoiceDownload, inlineVoiceDownload, voiceDownload, voiceSetup } from '../../../shared/lib/nativeVoice';
import { stripSpeechFillers } from '../../../shared/lib/speechFillers';
import { acpGetExtensions, acpReload, AttachmentChip, ContextMeter, describeError, listSlashCommands, matchSlashCommands, uploadName, uploadSrc, useBerth, type AcpAttachmentUpload, type AcpChatCaps, type AcpConfigOption, type AcpMcpAction, type AcpMcpServer, type ContextFill, type PromptQuote, type SlashAction, type SlashCommand, type SlashSource, type TranscriptMessage, useAttachments } from '../../../entities/session';
import { useDock } from '../../../shared/model/dock';
import { openSettings } from '../../../shared/model/nav';
import { isAvailable, showViewInActivePanel } from '../../../features/session-view-switch';
import { useClock } from '../model/clock';
import { claimChatMic, registerChatVoice } from '../model/chatVoiceCommands';
import ChatVoiceStrip from './ChatVoiceStrip.vue';
import { useMention } from '../model/useMention';
import { useComposerResize } from '../model/useComposerResize';
import { useVoiceLoop } from '../model/useVoiceLoop';
import { promptSkillAtCursor, promptSkillParts, type PromptPart } from '../model/promptSkills';
import OptionPicker from './OptionPicker.vue';
import McpPicker from './McpPicker.vue';
import ExtensionsPanel from './ExtensionsPanel.vue';
import AgentConfigPanel from './AgentConfigPanel.vue';
import ResumePicker from './ResumePicker.vue';
import CodexProfilePicker from './CodexProfilePicker.vue';

const NOTICE_MS = 3000;
const BLOCKED_NOTICE_MS = 8000;

const SLASH_QUERY = /^\/(\S*)$/;

type PopupItem = { key: string; label: string; description: string };

const props = defineProps<{ panelId?: string; messages: TranscriptMessage[]; suggestion: string | null; modelChip: string; sending: boolean; slashSource: SlashSource | null; stop: (() => Promise<void>) | null; send: (text: string, spoken: boolean, uploads?: AcpAttachmentUpload[]) => Promise<boolean>; quotes: readonly PromptQuote[]; caps: AcpChatCaps | null; options: readonly AcpConfigOption[]; mcp: readonly AcpMcpServer[]; refreshMcp: () => Promise<void>; controlMcp: (server: string, action: AcpMcpAction) => Promise<void>; worktreeId: string | null; context: ContextFill | null }>();
const emit = defineEmits<{ unquote: [label: string]; option: [id: string, value: string] }>();

const phone = useIsPhone();
const draft = shallowRef('');
const draftPending = shallowRef<ReadonlySet<number> | null>(null);
const caret = shallowRef<number | null>(null);
const composingDraft = shallowRef(false);
const nativeSkills = shallowRef(new Map<string, SlashCommand>());
const skillMirror = useTemplateRef<HTMLElement>('skillMirror');
const inputWidth = shallowRef(0);
const promptParts = computed<(PromptPart & { command?: boolean })[]>(() => {
  const full = draft.value.trim();
  const leading = SLASH_QUERY.exec(full)?.[1]?.toLowerCase();
  if (leading && !nativeSkills.value.has(leading)
    && (actionOf(leading) || visibleCommands.value.some((entry) => !entry.action && entry.name.toLowerCase() === leading))) {
    const start = draft.value.indexOf('/');
    return [{ text: draft.value.slice(0, start) }, { text: full, command: true }, { text: draft.value.slice(start + full.length) }];
  }
  return promptSkillParts(draft.value, nativeSkills.value);
});
const showSkillMirror = computed(() => promptParts.value.length > 0 && !composingDraft.value && !capturing.value);
const quotePreviewId = useId();
const openedQuote = shallowRef<string | null>(null);
const quotePreview = computed(() => props.quotes.find((quote) => quote.label === openedQuote.value));
let quoteTrigger: HTMLElement | null = null;
function toggleQuotePreview(quote: PromptQuote, event: Event) {
  quoteTrigger = event.currentTarget as HTMLElement;
  openedQuote.value = openedQuote.value === quote.label ? null : quote.label;
}
function closeQuotePreview() {
  openedQuote.value = null;
  quoteTrigger?.focus();
}
function removeQuote(label: string) {
  if (openedQuote.value === label) openedQuote.value = null;
  emit('unquote', label);
}
const input = useTemplateRef<{ $el: HTMLTextAreaElement }>('input');
const inputId = useId();
const resize = useComposerResize(input);
const slashList = useTemplateRef<HTMLElement>('slashList');
const modelPicker = useTemplateRef<InstanceType<typeof OptionPicker>>('modelPicker');
const effortPicker = useTemplateRef<InstanceType<typeof OptionPicker>>('effortPicker');
const modePicker = useTemplateRef<InstanceType<typeof OptionPicker>>('modePicker');
const mcpPicker = useTemplateRef<InstanceType<typeof McpPicker>>('mcpPicker');
const extensionsPanel = useTemplateRef<InstanceType<typeof ExtensionsPanel>>('extensionsPanel');
const agentConfigPanel = useTemplateRef<InstanceType<typeof AgentConfigPanel>>('agentConfigPanel');
const resumePicker = useTemplateRef<InstanceType<typeof ResumePicker>>('resumePicker');
const acpAgentId = computed(() => (props.slashSource && 'acpAgent' in props.slashSource ? props.slashSource.acpAgent : null));
const quotaChip = useTemplateRef<InstanceType<typeof SubscriptionLimitChip>>('quotaChip');
const quotaAgent = computed(() => acpAgentId.value ? useBerth()?.entities.value.agents.get(acpAgentId.value) : undefined);
const quotaProvider = computed(() => quotaAgent.value?.acp_provider ?? quotaAgent.value?.kind);
const listId = useId();
const commands = shallowRef<SlashCommand[]>([]);
const dismissed = shallowRef(false);
const active = shallowRef(0);
let commandsRun = 0;
const notice = shallowRef('');
const recordingFrom = shallowRef<number | null>(null);
let selection: readonly [number, number] | null = null;
let sendAfterDictation = false;
let releaseWake: (() => void) | null = null;
let noticeTimer: ReturnType<typeof setTimeout> | undefined;

function say(text: string, ms: number) {
  notice.value = text;
  clearTimeout(noticeTimer);
  noticeTimer = setTimeout(() => (notice.value = ''), ms);
}

const attachments = useAttachments(
  () => props.caps?.images ?? false,
  (text) => say(text, NOTICE_MS),
);
const mention = useMention(draft, () => (props.caps ? props.worktreeId : null));
const modelOption = computed(() => props.options.find((option) => option.category === 'Model'));
const effortOption = computed(() => props.options.find((option) => option.category === 'ThoughtLevel'));
const modeOption = computed(() => props.options.find((option) => option.category === 'Mode'));
const UNCYCLED_MODES: ReadonlySet<string> = new Set(['bypassPermissions', 'auto']);

function cycleMode(): boolean {
  const option = modeOption.value;
  const cycle = option?.choices.filter((choice) => !UNCYCLED_MODES.has(choice.value) || choice.value === option.current) ?? [];
  if (!option || cycle.length < 2) return false;
  const at = cycle.findIndex((choice) => choice.value === option.current);
  const next = cycle[(at + 1) % cycle.length];
  if (next && next.value !== option.current) emit('option', option.id, next.value);
  return true;
}

const ISSUES: Record<HoldToTalkIssue, PlainKey> = {
  denied: 'agents.sessionView.chatTalkDenied',
  short: 'agents.sessionView.chatTalkShort',
  empty: 'agents.sessionView.chatTalkEmpty',
  failed: 'agents.sessionView.chatTalkFailed',
  offline: 'voice.issue.offline',
  downloading: 'voice.issue.downloading',
  loading: 'voice.issue.loading',
  phrase: 'voice.issue.phrase',
};

const { activeKey } = useDock();

function draftContextForVoice() {
  const text = draft.value;
  if (!text) return undefined;
  const el = input.value?.$el;
  const start = el?.selectionStart ?? text.length;
  const end = el?.selectionEnd ?? text.length;
  return {
    before: text.slice(Math.max(0, start - 400), start),
    selected: end > start ? text.slice(start, Math.min(end, start + 400)) : undefined,
    after: text.slice(end, end + 400),
  };
}

const voice = useVoiceLoop({
  messages: () => props.messages,
  lang: speechLang,
  listen: () => talk.listen(),
  stop: () => talk.stopListening(),
  listening: () => talk.holding.value,
  working: () => Boolean(props.stop),
});
const talk = useHoldToTalk({
  onSend: async (text) => {
    if (!voice.active.value) {
      insertDictated(text);
      if (sendAfterDictation) void sendDraft();
      return;
    }
    voice.sent();
    if (!(await props.send(text, true))) voice.unsent();
    else voice.transcriptChanged();
  },
  onSettled: () => {
    if (voice.active.value) voice.onSettled();
    else finishCapture();
  },
  repoDir: () => {
    const berth = useBerth();
    if (!berth) return undefined;
    if (props.worktreeId) {
      for (const ws of berth.tree.value) {
        for (const proj of ws.projects) {
          const wt = proj.worktrees.find((item) => item.id === props.worktreeId);
          if (wt) return wt.path;
        }
      }
    }
    if (activeKey.value) {
      for (const ws of berth.tree.value) {
        for (const proj of ws.projects) {
          const wt = proj.worktrees.find(
            (item) => item.sessions.some((s) => s.key === activeKey.value) || item.ended.some((s) => s.key === activeKey.value),
          );
          if (wt) return wt.path;
        }
      }
    }
    return undefined;
  },
  draftContext: () => (voice.active.value ? undefined : draftContextForVoice()),
  onCleanupNotice: (reason) => say(t('voice.cleanupSkipped', { reason }), NOTICE_MS),
  onIssue: (issue, errorMessage) => {
    if (voice.active.value && issue !== 'short' && issue !== 'empty') endVoice();
    say(issue === 'failed' && errorMessage ? errorMessage : t(ISSUES[issue]), NOTICE_MS);
  },
});

const secure = isDesktop || window.isSecureContext;
const showTalk = computed(() => talk.supported && secure);
const talkBlocked = computed(() => !isDesktop && !showTalk.value);
const talkNeedsSetup = computed(() => isDesktop && !showTalk.value && voiceSetup.value?.platformSupported === true);
const showVoice = computed(() => showTalk.value && voice.supported);
const capturing = computed(() => !voice.active.value && (talk.holding.value || talk.recognising.value));
const recording = computed(() => capturing.value && talk.holding.value && talk.ready.value);
const clock = useClock(() => recordingFrom.value !== null);
const elapsed = computed(() => {
  const seconds = Math.max(0, Math.floor((clock.value - (recordingFrom.value ?? clock.value)) / 1000));
  return [Math.floor(seconds / 60), seconds % 60].map((part) => String(part).padStart(2, '0')).join(':');
});
const dictateShortcut = computed(() => shortcutLabel('voice.pushToTalk'));
const dictateLabel = computed(() => dictateShortcut.value ? t('chat.dictateWithKey', { key: dictateShortcut.value }) : t('chat.dictate'));
const dictateTooltip = computed(() => ({
  value: t('chat.dictate'),
  class: 'vr-dictation-tooltip',
  pt: { text: { 'data-shortcut': dictateShortcut.value || undefined } },
}));
const liveLabel = computed(() => {
  if (voice.active.value) return t('agents.sessionView.chatVoiceEnd');
  const key = shortcutLabel('voice.chatMode');
  return key ? t('chat.voiceWithKey', { key }) : t('chat.voiceMode');
});
const diffAvailable = computed(() => !!activeKey.value && isAvailable(activeKey.value, 'diff'));
const quickSending = shallowRef(false);
const quickMenu = useTemplateRef<InstanceType<typeof VMenu>>('quickMenu');
const quickItems = computed(() => [
  { label: t('chat.quick.tests'), testid: 'chat-quick-tests', disabled: quickSending.value, command: () => void sendQuick(t('chat.quick.tests')) },
  ...(diffAvailable.value ? [{ label: t('chat.quick.diff'), testid: 'chat-quick-diff', command: () => showViewInActivePanel('diff') }] : []),
]);

async function sendQuick(text: string) {
  if (quickSending.value) return;
  quickSending.value = true;
  try {
    await props.send(text, false);
  } finally {
    quickSending.value = false;
  }
}
const hiddenSuggestion = shallowRef<string | null>(null);
const shownSuggestion = computed(() => (draftPending.value || draft.value || props.suggestion === hiddenSuggestion.value ? null : props.suggestion));
const preparingVoice = computed(() => talk.holding.value && !talk.ready.value);
watch(talk.downloadingModel, (current, previous) => {
  if (current || inlineVoiceDownload.value === previous) inlineVoiceDownload.value = current;
}, { flush: 'sync' });
const download = computed(() => {
  const active = voiceDownload.value;
  return active?.role === 'dictation' && active.id === talk.downloadingModel.value ? active : null;
});
const preparationStatus = computed(() => {
  const dl = download.value;
  if (dl) return dl.verifying ? t('voice.verifying', { name: dl.name }) : t('voice.downloading', { name: dl.name, percent: dl.percent, total: dl.totalMb });
  return t(talk.downloadingModel.value ? 'voice.issue.downloading' : 'voice.loadingModel');
});
const listening = computed(() => voice.active.value && !voice.muted.value && voice.phase.value === 'listen' && talk.ready.value);
const voiceStatus = computed(() => {
  if (voice.phase.value === 'wait') return t('agents.sessionView.chatVoiceWaiting');
  if (voice.phase.value === 'speak') return t('agents.sessionView.chatVoiceSpeaking');
  if (voice.muted.value) return t('agents.sessionView.chatVoiceMuted');
  return t('agents.sessionView.chatVoiceListening');
});
const talkNote = computed(() => {
  if (recording.value) return t('chat.recording');
  if (talk.recognising.value) return t('voice.recognising');
  return notice.value;
});

watch(
  [() => props.messages, () => props.stop],
  () => voice.transcriptChanged(),
);

watch(
  () => props.quotes.length,
  (size, before) => {
    if (size > before) void nextTick(() => input.value?.$el.focus());
  },
);

onBeforeUnmount(() => clearTimeout(noticeTimer));

const reloading = shallowRef(false);
const DIRECT_ACTIONS: Readonly<Record<string, SlashAction>> = {
  diff: 'diff',
  mcp: 'mcp',
  settings: 'settings',
  config: 'config',
  skills: 'skills',
  resume: 'resume',
  model: 'model',
  effort: 'effort',
  mode: 'mode',
  permissions: 'mode',
  reload: 'reload',
  'reload-plugins': 'reload',
  'reload-skills': 'reload',
  'skills reload': 'reload',
};

function actionOf(name: string | undefined): SlashAction | undefined {
  const key = name?.trim().replace(/\s+/g, ' ').toLowerCase();
  if (!key) return undefined;
  const fromList = visibleCommands.value.find((command) => command.name.toLowerCase() === key)?.action;
  if (fromList) {
    if (fromList === 'mcp' && !props.mcp.length) return undefined;
    return fromList;
  }
  const source = props.slashSource;
  if (!source || !('acpAgent' in source)) return undefined;
  if (key === 'usage' && quotaProvider.value) return 'usage';
  const fallback = DIRECT_ACTIONS[key];
  if (fallback === 'diff' && !diffAvailable.value) return undefined;
  if (fallback === 'mcp' && !props.mcp.length) return undefined;
  if (fallback === 'model' && !modelOption.value) return undefined;
  if (fallback === 'effort' && !effortOption.value) return undefined;
  if (fallback === 'mode' && !modeOption.value) return undefined;
  return fallback;
}

async function runAction(action: SlashAction) {
  if (action === 'reload') {
    await reload();
    return;
  }
  draft.value = '';
  if (action === 'diff' && diffAvailable.value) showViewInActivePanel('diff');
  else if (action === 'mcp') mcpPicker.value?.open();
  else if (action === 'model') modelPicker.value?.open();
  else if (action === 'effort') effortPicker.value?.open();
  else if (action === 'mode') modePicker.value?.open();
  else if (action === 'settings') openSettings();
  else if (action === 'config') void agentConfigPanel.value?.open();
  else if (action === 'skills') void extensionsPanel.value?.open('skill');
  else if (action === 'plugins') void extensionsPanel.value?.open('plugin');
  else if (action === 'resume') void resumePicker.value?.open();
  else if (action === 'usage' && !quotaChip.value?.open()) say(t('chat.subscriptionLimits.notReported'), NOTICE_MS);
}

async function reload() {
  const source = props.slashSource;
  if (!source || !('acpAgent' in source) || reloading.value) return;
  reloading.value = true;
  draft.value = '';
  try {
    await acpReload(source.acpAgent);
    say(t('chat.slash.reload.done'), NOTICE_MS);
  } catch (error) {
    say(describeError(error), BLOCKED_NOTICE_MS);
  } finally {
    reloading.value = false;
  }
}

async function sendDraft() {
  if (capturing.value || draftPending.value) return;
  const submittedDraft = draft.value;
  const text = promptText.value;
  const isSlashCommand = text.startsWith('/');
  const action = actionOf(isSlashCommand ? text.slice(1) : undefined);
  if (action) {
    await runAction(action);
    return;
  }
  const uploads = attachments.uploads.value;
  if ((!text && !uploads.length) || props.sending) return;
  const submittedIds = new Set(attachments.pending.value.map((entry) => entry.id));
  draftPending.value = submittedIds;
  draft.value = '';
  input.value?.$el.focus({ preventScroll: true });
  let accepted = false;
  try {
    accepted = await props.send(text, false, uploads);
    if (accepted) for (const id of submittedIds) attachments.remove(id);
  } catch (error) {
    say(describeError(error), BLOCKED_NOTICE_MS);
  } finally {
    if (!accepted && submittedDraft) draft.value = [submittedDraft, draft.value].filter(Boolean).join('\n\n');
    draftPending.value = null;
  }
}

function fill(text: string) {
  draft.value = text;
  void nextTick(() => input.value?.$el.focus());
}

function dictatedDraft(text: string) {
  const current = draft.value;
  const [start, end] = selection ?? [current.length, current.length];
  const before = current.slice(0, start);
  const after = current.slice(end);
  const left = before && !/\s$/.test(before) ? ' ' : '';
  const right = after && !/^\s/.test(after) ? ' ' : '';
  return { text: before + left + text + right + after, caret: before.length + left.length + text.length };
}

const presentedDraft = computed(() => capturing.value && talk.transcript.value ? dictatedDraft(talk.transcript.value).text : draft.value);

function editDraft(text: string) {
  if (!capturing.value) draft.value = text;
}

function insertDictated(text: string) {
  const result = dictatedDraft(text);
  draft.value = result.text;
  if (!sendAfterDictation) say(t('chat.draftRecorded'), NOTICE_MS);
  if (!props.panelId || activeKey.value === props.panelId) focusDraft(result.caret);
}

function focusDraft(at?: number) {
  void nextTick(() => {
    const field = input.value?.$el;
    field?.focus();
    if (field && at !== undefined) field.setSelectionRange(at, at);
  });
}

function restore(texts: string[]) {
  const joined = texts.join('\n\n');
  fill(draft.value.trim() ? `${draft.value.trimEnd()}\n\n${joined}` : joined);
}

function snapshotDraft(): InboxDraft | undefined {
  const field = input.value?.$el as HTMLTextAreaElement | undefined;
  if (!field || draftPending.value) return;
  return { text: draft.value, start: field.selectionStart, end: field.selectionEnd, direction: field.selectionDirection };
}

function returnToDraft(saved: InboxDraft) {
  if (draftPending.value) return;
  if (!draft.value) draft.value = saved.text;
  requestAnimationFrame(() => {
    const field = input.value?.$el as HTMLTextAreaElement | undefined;
    if (!field || draft.value !== saved.text || (props.panelId && activeKey.value !== props.panelId)) return;
    field.focus({ preventScroll: true });
    field.setSelectionRange(saved.start, saved.end, saved.direction);
  });
}

defineExpose({ fill, restore, snapshotDraft, returnToDraft, focus: () => input.value?.$el.focus(), notify: (text: string) => say(text, BLOCKED_NOTICE_MS) });

const pendingAttachments = computed(() => attachments.pending.value.filter((entry) => !draftPending.value?.has(entry.id)));
const promptText = computed(() => stripSpeechFillers(draft.value).trim());
const canSend = computed(() => !!promptText.value || pendingAttachments.value.length > 0);

function attach(files: FileList | null | undefined) {
  if (files?.length) void attachments.add(Array.from(files));
}

function pickFiles() {
  const picker = document.createElement('input');
  picker.type = 'file';
  picker.multiple = true;
  picker.onchange = () => attach(picker.files);
  picker.click();
}

function onPaste(event: ClipboardEvent) {
  if (!props.caps || !event.clipboardData?.files.length) return;
  event.preventDefault();
  attach(event.clipboardData.files);
}

function onDrop(event: DragEvent) {
  if (props.caps) attach(event.dataTransfer?.files);
}

function acceptSuggestion() {
  if (shownSuggestion.value) draft.value = shownSuggestion.value;
}

const leadingSlash = computed(() => SLASH_QUERY.exec(draft.value)?.[1] ?? null);
const inlineSlash = computed(() => {
  if (leadingSlash.value !== null || composingDraft.value || caret.value === null) return null;
  const at = promptSkillAtCursor(draft.value, caret.value);
  const exact = at && nativeSkills.value.has(at.name.toLowerCase()) && at.end === caret.value;
  return exact ? null : at;
});
const slashQuery = computed(() => leadingSlash.value ?? inlineSlash.value?.name ?? null);

function syncSkillMirror() {
  const field = input.value?.$el;
  if (!field) return;
  inputWidth.value = field.clientWidth;
  if (skillMirror.value) skillMirror.value.scrollTop = field.scrollTop;
}
function onDraftCursor(event: Event) {
  const field = event.target as HTMLTextAreaElement;
  caret.value = field.selectionStart === field.selectionEnd ? field.selectionStart : null;
  void nextTick(syncSkillMirror);
}
watch(input, (field, _, onCleanup) => {
  if (!field?.$el) return;
  const observer = new ResizeObserver(syncSkillMirror);
  observer.observe(field.$el);
  onCleanup(() => observer.disconnect());
  syncSkillMirror();
}, { flush: 'post' });
watch(showSkillMirror, () => { void nextTick(syncSkillMirror); });
const visibleCommands = computed(() => commands.value.filter((command) => (command.action !== 'diff' || diffAvailable.value) && (command.action !== 'mcp' || props.mcp.length > 0)));
const slashItems = computed<PopupItem[]>(() => (slashQuery.value === null ? [] : matchSlashCommands(inlineSlash.value ? [...nativeSkills.value.values()] : visibleCommands.value, slashQuery.value).map((command) => ({ key: command.name, label: `/${command.name}`, description: command.description }))));
const mentionItems = computed<PopupItem[]>(() => mention.files.value.map((path) => ({ key: path, label: path, description: '' })));
const popupKind = computed(() => (dismissed.value ? null : slashItems.value.length ? 'slash' : mentionItems.value.length ? 'mention' : null));
const popupItems = computed(() => (popupKind.value === 'slash' ? slashItems.value : popupKind.value === 'mention' ? mentionItems.value : []));
const slashOpen = computed(() => popupItems.value.length > 0);
const activeId = computed(() => (slashOpen.value ? `${listId}-${active.value}` : undefined));

async function loadCommands() {
  const source = props.slashSource;
  if (!source) return;
  const run = ++commandsRun;
  const extensions = 'acpAgent' in source ? await acpGetExtensions(source.acpAgent).catch(() => []) : [];
  if (run !== commandsRun) return;
  const next = await listSlashCommands(source).catch(() => []);
  if (run !== commandsRun) return;
  commands.value = next;
  const enabled = new Set(extensions.filter(row => row.kind === 'skill' && row.enabled).map(row => row.name.toLowerCase()));
  nativeSkills.value = new Map(next.filter(command => !command.action && enabled.has(command.name.toLowerCase()))
    .map(command => [command.name.toLowerCase(), command]));
}

watch(() => props.slashSource, () => {
  commandsRun++;
  commands.value = [];
  nativeSkills.value = new Map();
  if (/(?:^|\s)\//.test(draft.value)) void loadCommands();
});
watch(() => /(?:^|\s)\//.test(draft.value), (hasSlash) => {
  if (hasSlash) void loadCommands();
});

watch([slashQuery, mention.query], ([slash, mentioned]) => {
  if (slash === null && mentioned === null) dismissed.value = false;
});

watch(popupItems, () => (active.value = 0));

function moveActive(step: number) {
  const size = popupItems.value.length;
  active.value = (active.value + step + size) % size;
  void nextTick(() => slashList.value?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: 'nearest' }));
}

function pickItem(item: PopupItem) {
  if (popupKind.value === 'mention') {
    draft.value = mention.strip();
    attachments.addPath(item.key);
    input.value?.$el.focus();
    return;
  }
  const context = inlineSlash.value;
  if (context) {
    const suffix = draft.value.slice(context.end);
    const insert = '/' + item.key + (!suffix || !/^\s/.test(suffix) ? ' ' : '');
    draft.value = draft.value.slice(0, context.start) + insert + suffix;
    caret.value = context.start + insert.length;
    focusDraft(caret.value);
    return;
  }
  const action = actionOf(item.key);
  if (action) {
    void runAction(action);
    return;
  }
  draft.value = `/${item.key} `;
  input.value?.$el.focus();
}

function onSlashKey(event: KeyboardEvent): boolean {
  if (!slashOpen.value || event.isComposing) return false;
  const current = popupItems.value[active.value];
  if (event.key === 'ArrowDown' || event.key === 'ArrowUp') moveActive(event.key === 'ArrowDown' ? 1 : -1);
  else if (event.key === 'Escape') {
    event.stopPropagation();
    dismissed.value = true;
  } else if (event.key === 'Tab' && !event.shiftKey && current) pickItem(current);
  else if (event.key === 'Enter' && !event.shiftKey && current && (popupKind.value === 'mention' || current.key.toLowerCase() !== slashQuery.value?.toLowerCase())) pickItem(current);
  else return false;
  event.preventDefault();
  return true;
}

function onKey(event: KeyboardEvent) {
  if (capturing.value && event.key === 'Enter' && !event.shiftKey && !event.isComposing) {
    event.preventDefault();
    event.stopPropagation();
    if (!event.repeat && (recording.value || talk.recognising.value)) {
      sendAfterDictation = true;
      talk.letGo();
    }
    return;
  }
  if (capturing.value && event.key === 'Escape' && !event.isComposing) {
    event.preventDefault();
    event.stopPropagation();
    discardRecording();
    return;
  }
  if (onSlashKey(event)) return;
  if (voice.active.value && event.key === 'Escape' && !event.isComposing) {
    event.preventDefault();
    event.stopPropagation();
    endVoiceToDraft();
    return;
  }
  if (!capturing.value && !voice.active.value && event.key === 'Tab' && event.shiftKey && !event.isComposing && cycleMode()) {
    event.preventDefault();
    return;
  }
  if (event.key === 'Tab' && !event.shiftKey && shownSuggestion.value) {
    event.preventDefault();
    acceptSuggestion();
    return;
  }
  if (event.key === 'Escape' && !event.isComposing && shownSuggestion.value) {
    event.preventDefault();
    event.stopPropagation();
    hiddenSuggestion.value = shownSuggestion.value;
    return;
  }
  if (event.key !== 'Enter' || event.shiftKey || event.isComposing) return;
  event.preventDefault();
  void sendDraft();
}

function explainBlocked() {
  notice.value = t(secure ? 'chat.talkUnavailable' : 'chat.talkNeedsHttps');
  clearTimeout(noticeTimer);
  noticeTimer = setTimeout(() => (notice.value = ''), BLOCKED_NOTICE_MS);
}

function freeMicrophone() {
  releaseWake?.();
  releaseWake = null;
}

function finishCapture() {
  recordingFrom.value = null;
  selection = null;
  sendAfterDictation = false;
  freeMicrophone();
}

function toggleDictation() {
  if (!showTalk.value || voice.active.value || talk.recognising.value || preparingVoice.value) return;
  if (recording.value) {
    talk.letGo();
    return;
  }
  const field = input.value?.$el;
  selection = field ? [field.selectionStart, field.selectionEnd] : null;
  notice.value = '';
  releaseWake = claimChatMic(releaseCapture);
  talk.hold();
}

function cancelPreparation() {
  const model = talk.downloadingModel.value;
  if (voice.active.value) endVoice();
  else discardRecording();
  if (model) void cancelVoiceDownload(model).catch(() => say(t(ISSUES.failed), NOTICE_MS));
}

function discardRecording() {
  const at = selection?.[0];
  talk.stopListening();
  finishCapture();
  say(t('chat.recordingDiscarded'), NOTICE_MS);
  focusDraft(at);
}

function stopAgentTurn() {
  if (voice.active.value) voice.unsent();
  void props.stop?.();
}

function endVoice() {
  voice.end();
  freeMicrophone();
}

function endVoiceToDraft() {
  endVoice();
  focusDraft();
}

function toggleVoice() {
  if (voice.active.value) {
    endVoiceToDraft();
    return;
  }
  if (!showVoice.value || capturing.value) return;
  notice.value = '';
  releaseWake = claimChatMic(releaseCapture);
  voice.start();
  void nextTick(() => recordStrip.value?.focusStop());
}

const recordStrip = useTemplateRef<InstanceType<typeof ChatVoiceStrip>>('recordStrip');
watch(recording, (active) => {
  if (!active) return;
  recordingFrom.value = Date.now();
  focusDraft(selection?.[1]);
});
watch(() => props.panelId, (id, _, cleanup) => {
  if (id) cleanup(registerChatVoice(id, { dictate: toggleDictation, converse: toggleVoice }));
}, { immediate: true });
watch(activeKey, (key) => {
  if (props.panelId && key !== props.panelId && voice.active.value) endVoice();
});
function releaseCapture() {
  if (voice.active.value) endVoice();
  talk.stopListening();
  finishCapture();
}
onBeforeUnmount(releaseCapture);
onDeactivated(releaseCapture);
</script>

<template>
  <form class="composer" data-testid="chat-composer" :data-phone="phone || undefined" @submit.prevent="sendDraft">
    <p v-if="!preparingVoice && !capturing && talkNote" class="talk-note" data-testid="chat-talk-note" role="status">{{ talkNote }}</p>
    <div class="box" :style="phone ? undefined : resize.style.value" @dragover.prevent @drop.prevent="onDrop">
        <div
          v-if="!phone"
          v-tooltip="t('chat.resize.hint')"
          class="resize-edge"
          role="separator"
          tabindex="0"
          aria-orientation="horizontal"
          :aria-label="t('chat.resize.label')"
          :aria-controls="inputId"
          :aria-valuemin="resize.bounds.value?.min"
          :aria-valuemax="resize.bounds.value?.max"
          :aria-valuenow="resize.bounds.value?.current"
          data-testid="chat-height-resize"
          @pointerdown="resize.start"
          @pointermove="resize.move"
          @pointerup="resize.end"
          @pointercancel="resize.end"
          @lostpointercapture="resize.end"
          @dblclick.prevent="resize.reset"
          @keydown="resize.key"
        />
      <ChatVoiceStrip v-if="preparingVoice" ref="recordStrip" mode="prepare" :status="preparationStatus" :progress="download && !download.verifying ? download.percent : null" @discard="cancelPreparation" />
      <ChatVoiceStrip v-else-if="recording" ref="recordStrip" mode="record" :status="talkNote" :elapsed="elapsed" @stop="toggleDictation" @discard="discardRecording" />
      <ChatVoiceStrip v-else-if="voice.active.value" ref="recordStrip" mode="live" :phase="voice.phase.value" :status="voiceStatus" :listening="listening" :muted="voice.muted.value" :interim="talk.transcript.value" @mute="voice.toggleMute" @discard="endVoiceToDraft" @stop="voice.skipSpeech" />
      <ChatVoiceStrip v-else-if="talk.recognising.value" mode="prepare" :status="talkNote" @discard="discardRecording" />
      <ul v-if="slashOpen && !capturing" :id="listId" ref="slashList" class="slash" role="listbox" :aria-label="t(popupKind === 'mention' ? 'chat.mention.list' : 'chat.slash.list')" :data-testid="popupKind === 'mention' ? 'chat-mention-list' : 'chat-slash-list'">
        <li v-for="(item, index) in popupItems" :id="`${listId}-${index}`" :key="item.key" class="slash-item" role="option" :aria-selected="index === active" :data-name="item.key" :data-testid="popupKind === 'mention' ? 'chat-mention-item' : 'chat-slash-item'" @pointerdown.prevent @click="pickItem(item)">
          <span class="slash-name">{{ item.label }}</span>
          <span v-if="item.description" v-tooltip="item.description" class="slash-description">{{ item.description }}</span>
        </li>
      </ul>
      <div v-if="pendingAttachments.length" class="quotes" data-testid="chat-pending-attachments">
        <AttachmentChip v-for="entry in pendingAttachments" :key="entry.id" :label="uploadName(entry.upload)" :src="uploadSrc(entry.upload)" removable @remove="attachments.remove(entry.id)" />
      </div>
      <div v-if="quotes.length" class="quotes" data-testid="chat-quotes">
        <span v-for="quote in quotes" :key="quote.label" class="quote" data-testid="chat-quote">
          <VButton class="quote-open" size="small" text severity="secondary" :aria-expanded="quotePreview?.label === quote.label" :aria-controls="quotePreview?.label === quote.label ? quotePreviewId : undefined" :aria-label="t('agents.sessionView.chatQuotePreview', { label: quote.label })" data-testid="chat-quote-open" @click="toggleQuotePreview(quote, $event)" @keydown.esc.stop="closeQuotePreview">
            <ChevronDown :size="13" aria-hidden="true" />
            <span class="quote-name">{{ quote.label }}</span>
          </VButton>
          <VButton class="unquote" text severity="secondary" size="small" :aria-label="t('agents.sessionView.chatQuoteRemove', { label: quote.label })" data-testid="chat-quote-remove" @click="removeQuote(quote.label)">
            <template #icon><X :size="12" /></template>
          </VButton>
        </span>
      </div>
      <pre v-if="quotePreview" :id="quotePreviewId" class="quote-preview" tabindex="0" role="region" :aria-label="t('agents.sessionView.chatQuotePreview', { label: quotePreview.label })" data-testid="chat-quote-preview" @keydown.esc.stop.prevent="closeQuotePreview">{{ quotePreview.text }}</pre>
      <div class="field">
        <div v-if="!recording && showSkillMirror" ref="skillMirror" class="skill-mirror" :style="{ width: inputWidth ? inputWidth + 'px' : '100%' }" aria-hidden="true">
          <template v-for="(part, index) in promptParts" :key="index"><mark v-if="part.skill || part.command" :class="{ command: part.command }" :data-testid="part.command ? 'chat-prompt-command' : 'chat-prompt-skill'">{{ part.text }}</mark><template v-else>{{ part.text }}</template></template>{{ draft.endsWith('\n') ? '\u200b' : '' }}
        </div>
        <VTextarea
          :id="inputId"
          :readonly="capturing"
          ref="input"
          :model-value="presentedDraft"
          @update:model-value="editDraft"
          class="input"
          rows="1"
          :placeholder="shownSuggestion ? '' : t(quotes.length ? 'agents.sessionView.chatPlaceholderQuoted' : 'agents.sessionView.chatPlaceholder')"
          :aria-label="t('agents.sessionView.chatPlaceholder')"
          role="combobox"
          aria-autocomplete="list"
          :aria-expanded="slashOpen"
          :aria-controls="slashOpen ? listId : undefined"
          :aria-activedescendant="activeId"
          :data-skill-highlight="showSkillMirror || undefined"
          data-testid="chat-input"
          @input="onDraftCursor"
          @click="onDraftCursor"
          @keyup="onDraftCursor"
          @select="onDraftCursor"
          @scroll.passive="syncSkillMirror"
          @compositionstart="composingDraft = true"
          @compositionend="composingDraft = false"
          @keydown="onKey"
          @paste="onPaste"
        />
        <div v-if="shownSuggestion && !capturing" class="ghost" data-testid="chat-suggestion">
          <span class="ghost-text">{{ shownSuggestion }}</span>
          <VButton v-tooltip="t('agents.sessionView.chatSuggestion')" class="keycap" :label="t('chat.tabKey')" text severity="secondary" size="small" tabindex="-1" @click="acceptSuggestion" />
        </div>
      </div>
      <div class="foot">
        <template v-if="caps">
          <VButton class="attach vr-compact-icon" text severity="secondary" size="small" :aria-label="t('chat.attach.button')" data-testid="chat-attach" @click="pickFiles">
            <template #icon><Paperclip :size="14" /></template>
          </VButton>
        </template>
        <CodexProfilePicker v-if="acpAgentId" :key="acpAgentId" :agent-id="acpAgentId" :sending="sending" />
        <OptionPicker v-if="modelOption" ref="modelPicker" :option="modelOption" kind="model" @pick="(id, value) => emit('option', id, value)" />
        <span v-else-if="modelChip" v-tooltip="modelChip" class="model" data-testid="chat-model">{{ modelChip }}</span>
        <SubscriptionLimitChip ref="quotaChip" :provider="quotaProvider" :model="quotaAgent?.model ?? modelChip" placement="inline" />
        <OptionPicker v-if="effortOption" ref="effortPicker" :option="effortOption" kind="effort" @pick="(id, value) => emit('option', id, value)" />
        <OptionPicker v-if="modeOption" ref="modePicker" :option="modeOption" kind="mode" @pick="(id, value) => emit('option', id, value)" />
        <McpPicker v-if="mcp.length" ref="mcpPicker" :servers="mcp" :manage="caps?.mcp === 'toggle'" :refresh="refreshMcp" :control="controlMcp" />
        <ExtensionsPanel v-if="acpAgentId" ref="extensionsPanel" :agent-id="acpAgentId" />
        <AgentConfigPanel v-if="acpAgentId" ref="agentConfigPanel" :agent-id="acpAgentId" />
        <ResumePicker ref="resumePicker" :worktree-id="worktreeId" />
        <div class="tail">
          <span class="room"><span v-if="draftPending" class="send-feedback" role="status" data-testid="chat-pending-send">{{ t('chat.sending') }}</span></span>
          <ContextMeter v-if="context" :fill="context" compact />
          <VButton v-if="talkBlocked" v-tooltip="t(secure ? 'chat.talkUnavailable' : 'chat.talkNeedsHttps')" class="talk blocked vr-compact-icon" text severity="secondary" rounded size="small" aria-disabled="true" :aria-label="t('chat.talkMode')" data-testid="chat-talk-blocked" @click="explainBlocked">
            <template #icon><Mic :size="14" /></template>
          </VButton>
          <VButton v-else-if="talkNeedsSetup" v-tooltip="t('voice.settings.setup.chatHint')" class="talk blocked vr-compact-icon" text severity="secondary" rounded size="small" :aria-label="t('voice.settings.setup.chatHint')" data-testid="chat-talk-setup" @click="openSettings('voice')">
            <template #icon><Mic :size="14" /></template>
          </VButton>
          <VButton v-else-if="showTalk && !capturing && !voice.active.value" v-tooltip.top="dictateTooltip" class="talk vr-compact-icon" text severity="secondary" size="small" :disabled="capturing || voice.active.value" :aria-label="dictateLabel" data-testid="chat-talk" @click="toggleDictation">
            <template #icon><Mic :size="14" /></template>
          </VButton>
          <VButton v-if="showVoice && !capturing && !voice.active.value" v-tooltip="liveLabel" class="talk vr-compact-icon" text severity="secondary" size="small" :disabled="capturing" :aria-pressed="voice.active.value" :aria-label="liveLabel" data-testid="chat-voice-start" @click="toggleVoice">
            <template #icon><Radio :size="14" /></template>
          </VButton>
          <VButton v-if="phone" class="talk vr-compact-icon" text severity="secondary" size="small" :aria-label="t('chat.quick.more')" aria-haspopup="menu" data-testid="chat-quick-more" @click="quickMenu?.toggle($event)">
            <template #icon><Ellipsis :size="16" /></template>
          </VButton>
          <VMenu v-if="phone" ref="quickMenu" :model="quickItems" :label="t('chat.quick.more')" />
          <VButton v-if="stop && !canSend && !draftPending" v-tooltip="t('agents.sessionView.chatStop')" class="send foot-stop" severity="danger" :aria-label="t('agents.sessionView.chatStop')" data-testid="chat-stop" @click="stopAgentTurn">
            <template #icon><Square :size="12" fill="currentColor" /></template>
          </VButton>
          <VButton v-else class="send" type="submit" :disabled="!canSend || sending || capturing || draftPending !== null" :aria-busy="sending || draftPending !== null" :aria-label="t('agents.sessionView.chatSend')" data-testid="chat-send">
            <template #icon><ArrowUp :size="14" /></template>
          </VButton>
        </div>
      </div>
    </div>
  </form>
</template>

<style scoped>

.composer {
  display: flex;
  flex: none;
  flex-direction: column;
  gap: 10px;
  box-sizing: border-box;
  width: var(--chat-column-width, auto);
  margin-left: var(--chat-column-left, var(--vr-space-4));
  margin-right: var(--vr-space-4);
  padding: 0 0 var(--vr-space-4);
}

.composer[data-phone] {
  width: auto;
  margin-right: 0;
  margin-left: 0;
  padding: 10px 14px var(--vr-space-3);
  border-top: 1px solid var(--vr-color-border);
}

.box {
  container: voice-composer / inline-size;
  position: relative;
  display: flex;
  flex-direction: column;
  --vr-composer-foreground: var(--vr-theme-chat-text, var(--vr-color-text));
  background: var(--vr-theme-composer, var(--vr-color-surface));
  border: 1px solid var(--vr-theme-border, var(--vr-color-border-strong));
  border-radius: var(--vr-radius-2xl);
}

.resize-edge {
  position: absolute;
  inset: -6px 20% auto;
  z-index: 1;
  display: grid;
  height: 12px;
  place-items: center;
  cursor: ns-resize;
  touch-action: none;
  user-select: none;
}

.resize-edge::after {
  width: var(--vr-space-6);
  height: 3px;
  background: var(--vr-color-border-strong);
  border-radius: var(--vr-radius-sm);
  content: '';
}

.resize-edge:hover::after,
.resize-edge:focus-visible::after {
  background: var(--vr-color-focus);
}

.box:focus-within {
  border-color: var(--vr-theme-accent, var(--vr-color-focus));
}

.box :deep(textarea) {
  color: var(--vr-composer-foreground);
}

.box :deep(textarea::placeholder) {
  color: var(--vr-theme-muted-text, var(--vr-color-text-subtle));
}

.slash {
  position: absolute;
  right: 0;
  bottom: calc(100% + var(--vr-space-1));
  left: 0;
  z-index: 2;
  max-height: min(320px, 45vh);
  margin: 0;
  padding: var(--vr-space-1);
  overflow-y: auto;
  list-style: none;
  background: var(--vr-color-surface);
  border: 1px solid var(--vr-color-border-strong);
  border-radius: var(--vr-radius-lg);
  box-shadow: var(--vr-shadow-popover);
}

.slash-item {
  display: flex;
  align-items: baseline;
  gap: var(--vr-space-3);
  min-width: 0;
  min-height: var(--vr-size-row);
  padding: var(--vr-space-1) var(--vr-space-2);
  font-size: var(--vr-font-size-control);
  cursor: pointer;
  border-radius: var(--vr-radius-md);
}

.slash-item[aria-selected='true'] {
  background: var(--vr-color-nav-active);
}

.slash-item:hover {
  background: var(--vr-color-nav-hover);
}

.slash-name {
  flex: none;
  max-width: 50%;
  overflow: hidden;
  color: var(--vr-color-text);
  font-family: var(--vr-font-mono);
  white-space: nowrap;
  text-overflow: ellipsis;
}

.slash-description {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  color: var(--vr-color-text-muted);
  white-space: nowrap;
  text-overflow: ellipsis;
}

:root[data-vr-viewport='phone'] .slash-item {
  flex-direction: column;
  align-items: stretch;
  justify-content: center;
  gap: 0;
}

:root[data-vr-viewport='phone'] .slash-name {
  max-width: none;
}

.quotes {
  display: flex;
  flex-wrap: wrap;
  gap: var(--vr-space-2);
  padding: 10px var(--vr-space-3) 0;
}

.quote {
  display: inline-flex;
  align-items: center;
  gap: var(--vr-space-2);
  min-width: 0;
  max-width: 100%;
  height: 28px;
  padding-inline-end: var(--vr-space-1);
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-xs);
  background: var(--vr-color-surface-muted);
  border-radius: var(--vr-radius-sm);
  border: 1px solid var(--vr-color-border);
}

.quote .quote-open {
  min-width: 0;
  min-height: 0;
  height: 26px;
  padding: 0 var(--vr-space-1) 0 var(--vr-space-2);
  border-radius: inherit;
  font: inherit;
}

.quote-open[aria-expanded='true'] svg { transform: rotate(180deg); }

.quote-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.quote-preview {
  box-sizing: border-box;
  max-height: min(36vh, 240px);
  overflow: auto;
  margin: var(--vr-space-2) var(--vr-space-3) 0;
  padding: var(--vr-space-2) var(--vr-space-3);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-sm);
  background: var(--vr-color-surface-sunken);
  color: var(--vr-color-text);
  font: var(--vr-font-size-xs)/1.6 var(--vr-font-mono);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}

.unquote {
  flex: none;
  width: 16px;
  height: 16px;
}

.field {
  position: relative;
}

.ghost {
  position: absolute;
  inset: 0;
  display: flex;
  align-items: flex-start;
  gap: var(--vr-space-2);
  padding: var(--vr-space-3) 14px;
  overflow: hidden;
  font-size: var(--vr-font-size-sm);
  line-height: 1.57;
  color: var(--vr-color-text-subtle);
  pointer-events: none;
}

.ghost-text {
  min-width: 0;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.keycap {
  flex: none;
  height: auto;
  min-height: 0;
  padding: 0 5px;
  margin-top: 3px;
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-key);
  line-height: 1.6;
  color: var(--vr-color-text-subtle);
  pointer-events: auto;
  border: 1px solid var(--vr-color-border-strong);
  border-radius: var(--vr-radius-chip);
}

.input {
  display: block;
  width: 100%;
  min-width: 0;
  box-sizing: border-box;
  height: var(--chat-input-height, auto);
  min-height: calc(1lh + 2 * var(--vr-space-3));
  max-height: var(--chat-input-limit, 40vh);
  field-sizing: content;
  overflow-y: auto;
  padding: var(--vr-space-3) 14px;
  color: var(--vr-color-text);
  font: inherit;
  font-size: var(--vr-font-size-sm);
  line-height: 1.57;
  resize: none;
  background: none;
  border: 0;
  border-radius: 0;
  box-shadow: none;
  outline: none;
}

.skill-mirror {
  position: absolute;
  inset: 0 auto 0 0;
  box-sizing: border-box;
  overflow: hidden;
  padding: var(--vr-space-3) 14px;
  pointer-events: none;
  color: var(--vr-color-text);
  font: inherit;
  font-size: var(--vr-font-size-sm);
  line-height: 1.57;
  white-space: pre-wrap;
  overflow-wrap: break-word;
}
.skill-mirror mark {
  --skill-fill: color-mix(in srgb, var(--vr-color-link) 24%, transparent);
  color: var(--vr-color-text);
  -webkit-text-stroke: 0.4px currentColor;
  background: var(--skill-fill);
  box-shadow: 0 0 0 1px var(--skill-fill);
  border-radius: 4px;
}
.skill-mirror mark.command {
  --skill-fill: color-mix(in srgb, var(--vr-status-feedback) 24%, transparent);
}
.input[data-skill-highlight='true'] {
  position: relative;
  color: transparent;
  caret-color: var(--vr-color-text);
}
.input[data-skill-highlight='true']::selection {
  color: var(--vr-color-text);
  background: color-mix(in srgb, var(--vr-color-accent) 45%, transparent);
}

.foot {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-1) var(--vr-space-2);
  min-width: 0;
  padding: var(--vr-space-1) var(--vr-space-2) var(--vr-space-2) 10px;
}

.model {
  display: inline-flex;
  flex: 0 1 auto;
  align-items: center;
  min-width: 0;
  max-width: 100%;
  height: 26px;
  padding: 0 var(--vr-space-2);
  overflow: hidden;
  font-size: var(--vr-font-size-control);
  color: var(--vr-color-text-muted);
  white-space: nowrap;
  text-overflow: ellipsis;
  background: var(--vr-color-surface-muted);
  border-radius: var(--vr-radius-control);
}

.tail {
  display: flex;
  flex: 1 0 auto;
  align-items: center;
  gap: var(--vr-space-2);
}

.room {
  flex: 1;
  min-width: 0;
}

.send-feedback {
  color: var(--vr-color-text-subtle);
  font-size: var(--vr-font-size-key);
  white-space: nowrap;
}

.attach,
.talk {
  flex: none;
}

.send {
  flex: none;
}

.talk.blocked {
  opacity: 0.5;
}

.talk[aria-pressed='true'] {
  color: var(--vr-color-focus);
  background: var(--vr-color-nav-active);
}

.composer[data-phone] .talk {
  width: 40px;
  height: 40px;
}

.talk-note {
  min-width: 0;
  margin: 0;
  font-size: var(--vr-font-size-sm);
  color: var(--vr-color-text-muted);
  overflow-wrap: anywhere;
}

.talk-note[data-cancelling] {
  color: var(--vr-color-danger);
}
</style>
