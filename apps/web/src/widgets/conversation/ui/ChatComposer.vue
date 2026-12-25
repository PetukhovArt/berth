<script setup lang="ts">
import type { InboxDraft } from '../../../features/attention';
import { computed, nextTick, onActivated, onBeforeUnmount, onDeactivated, shallowRef, useId, useTemplateRef, watch, type Ref } from 'vue';
import { isDesktop } from '../../../bridge';
import { hasReportedLimit, SubscriptionLimitChip, useExpiredSubscriptionLimits, useSubscriptionLimits } from '../../../entities/subscription-limits';
import { ArrowUp, ChevronDown, Ellipsis, Mic, Paperclip, Plus, Rows2, Layers, Square, X } from '../../../shared/ui/icons';
import { VButton, VTextarea, useIsPhone, vTooltip, VIconButton } from '../../../shared/ui/kit';
import FilePicker from '../../../shared/ui/FilePicker.vue';
import { t } from '../../../shared/lib/i18n/i18n';
import type { PlainKey } from '../../../shared/lib/i18n/translate';
import { shortcutLabel } from '../../../shared/lib/commands/keymap';
import { speechLang, useHoldToTalk, type HoldToTalkIssue } from '../../../shared/lib/dictation';
import { cancelVoiceDownload, inlineVoiceDownload, voiceDownload, voiceSetup } from '../../../shared/lib/nativeVoice';
import { stripSpeechFillers } from '../../../shared/lib/speechFillers';
import { acpGetExtensions, acpReload, ATTACH_BUDGET, uploadWeight, clipboardFiles, AttachmentChip, attachmentName, attachmentUpload, ContextMeter, describeError, ensureModelCatalog, fallbackConfigOptions, listSlashCommands, matchSlashCommands, uploadSrc, useBerth, type AcpAttachment, type AcpAttachmentUpload, type AcpChatCaps, type AcpConfigOption, type AcpMcpAction, type AcpMcpServer, type ContextFill, type PromptQuote, type SlashAction, type SlashCommand, type SlashSource, type TranscriptMessage, useAttachments } from '../../../entities/session';
import { createComposerDraft, type ComposerDraft } from '../model/composerDrafts';
import { useDock } from '../../../shared/model/dock';
import { openSettings } from '../../../shared/model/nav';
import { isAvailable, showViewInActivePanel } from '../../../features/session-view-switch';
import { useClock } from '../model/clock';
import { parseFocusCommand, setChatFocusMode, toggleChatFocusMode, type FocusCommand } from '../model/chatFocus';
import { registerChatVoice } from '../model/chatVoiceCommands';
import { claimVoiceMic, SpeechActionButton, VoiceModeStrip } from '../../../features/voice-input';
import { useVoiceLoop } from '../model/useVoiceLoop';
import { useMention } from '../model/useMention';
import { useComposerResize } from '../model/useComposerResize';
import { promptSkillAtCursor, promptSkillParts, type PromptPart } from '../model/promptSkills';
import OptionPicker from './OptionPicker.vue';
import ModelUsagePicker from './ModelUsagePicker.vue';
import PhoneSessionUsage from './PhoneSessionUsage.vue';
import ChatToolsOverlay from './ChatToolsOverlay.vue';
import McpPicker from './McpPicker.vue';
import ExtensionsPanel from './ExtensionsPanel.vue';
import AgentConfigPanel from './AgentConfigPanel.vue';
import ResumePicker from './ResumePicker.vue';
import CodexProfilePicker from './CodexProfilePicker.vue';

const NOTICE_MS = 3000;
const BLOCKED_NOTICE_MS = 8000;

const SLASH_QUERY = /^\/(\S*)$/;

type PopupItem = { key: string; label: string; description: string };

type Submit = (text: string, spoken: boolean, uploads?: AcpAttachmentUpload[]) => Promise<boolean>;
type SessionControls = {
  messages: TranscriptMessage[]; suggestion: string | null; modelChip: string; slashSource: SlashSource | null;
  stop: (() => Promise<void>) | null; quotes: readonly PromptQuote[]; caps: AcpChatCaps | null; options: readonly AcpConfigOption[];
  mcp: readonly AcpMcpServer[]; refreshMcp: () => Promise<void>; controlMcp: (server: string, action: AcpMcpAction) => Promise<void>;
  worktreeId: string | null; context: ContextFill | null;
};
type ComposerMode = ({ mode?: 'session' } & SessionControls) | ({ mode: 'text' | 'channel' } & Partial<SessionControls>);
const props = withDefaults(defineProps<ComposerMode & {
  panelId?: string; sending: boolean; send: Submit; sendDisabled?: boolean;
  draftState?: Ref<string>; composerDraft?: ComposerDraft; inputLabel?: string;
}>(), { mode: 'session', messages: () => [], quotes: () => [], options: () => [], mcp: () => [], worktreeId: null, context: null });
const emit = defineEmits<{ requestCommands: []; unquote: [label: string]; option: [id: string, value: string] }>();

const phone = useIsPhone();
const phoneEditing = shallowRef(false);
const box = useTemplateRef<HTMLElement>('box');
const width = shallowRef(0);
const inlineMeters = computed(() => !phone.value && width.value >= (props.stop ? 420 : 326));
const attachInTools = computed(() => !phone.value && width.value > 0 && width.value < 300);
const speechInTools = computed(() => props.mode === 'session' && !phone.value && width.value > 0 && width.value < 280);
const more = useTemplateRef<{ $el: HTMLElement }>('more');
const toolsPopover = useTemplateRef<InstanceType<typeof ChatToolsOverlay>>('toolsPopover');
const toolsPanel = useTemplateRef<HTMLElement>('toolsPanel');
const toolsOpen = shallowRef(false);
let focusOnToolsShow = false;
const devCompare = import.meta.env.DEV;
const limitsView = shallowRef<'auto' | 'summary' | 'table'>('auto');
watch(box, (element, _, onCleanup) => {
  if (!element) return;
  const measure = () => { width.value = element.clientWidth; };
  const resizeViewport = () => {
    measure();
    if (!phone.value) void handOffQuotaFocus();
  };
  const observer = new ResizeObserver(measure);
  measure();
  observer.observe(element);
  window.addEventListener('resize', resizeViewport, true);
  onCleanup(() => {
    observer.disconnect();
    window.removeEventListener('resize', resizeViewport, true);
  });
}, { flush: 'post' });
const composerDraft = props.composerDraft ?? createComposerDraft(props.draftState);
const { text: draft, pending: draftPending, restoredAttachments } = composerDraft;
const caret = shallowRef<number | null>(null);
const composingDraft = shallowRef(false);
const enabledSkills = shallowRef(new Set<string>());
const nativeSkills = computed(() => new Map(commands.value.filter(command => !command.action && enabledSkills.value.has(command.name.toLowerCase()))
  .map(command => [command.name.toLowerCase(), command])));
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
const modelPicker = useTemplateRef<InstanceType<typeof ModelUsagePicker>>('modelPicker');
const effortPicker = useTemplateRef<InstanceType<typeof OptionPicker>>('effortPicker');
const modePicker = useTemplateRef<InstanceType<typeof OptionPicker>>('modePicker');
const mcpPicker = useTemplateRef<InstanceType<typeof McpPicker>>('mcpPicker');
const extensionsPanel = useTemplateRef<InstanceType<typeof ExtensionsPanel>>('extensionsPanel');
const agentConfigPanel = useTemplateRef<InstanceType<typeof AgentConfigPanel>>('agentConfigPanel');
const resumePicker = useTemplateRef<InstanceType<typeof ResumePicker>>('resumePicker');
const acpAgentId = computed(() => (props.slashSource && 'acpAgent' in props.slashSource ? props.slashSource.acpAgent : null));
const quotaTelemetry = useTemplateRef<HTMLElement>('quotaTelemetry');
const quotaChip = useTemplateRef<InstanceType<typeof SubscriptionLimitChip>>('quotaChip');
const quotaAgent = computed(() => acpAgentId.value ? useBerth()?.entities.value.agents.get(acpAgentId.value) : undefined);
const quotaProvider = computed(() => quotaAgent.value?.acp_provider ?? quotaAgent.value?.kind);
const quotaWindows = useSubscriptionLimits(quotaProvider);
const expiredQuotaWindows = useExpiredSubscriptionLimits(quotaProvider);
const phoneUsage = useTemplateRef<InstanceType<typeof PhoneSessionUsage>>('phoneUsage');
const reportedLimits = computed(() => quotaWindows.value.some(hasReportedLimit));
const quotaPlacement = computed(() => inlineMeters.value && reportedLimits.value ? 'meter' : 'compact');
const listId = useId();
const externalCommands = shallowRef<SlashCommand[]>([]);
const commands = computed(() => props.slashSource && 'acpAgent' in props.slashSource ? props.slashSource.commands : externalCommands.value);
const dismissed = shallowRef(false);
const active = shallowRef(0);
let commandsRun = 0;
const notice = shallowRef('');
const recordingFrom = shallowRef<number | null>(null);
let selection: { draft: string; start: number; end: number; direction: HTMLTextAreaElement['selectionDirection'] } | null = null;
let sendAfterDictation = false;
let releaseWake: (() => void) | null = null;
let noticeTimer: ReturnType<typeof setTimeout> | undefined;

function dismissNotice() {
  clearTimeout(noticeTimer);
  noticeTimer = undefined;
  notice.value = '';
}

function say(text: string, ms: number) {
  notice.value = text;
  clearTimeout(noticeTimer);
  noticeTimer = setTimeout(() => {
    noticeTimer = undefined;
    notice.value = '';
  }, ms);
}

const attachments = useAttachments(
  () => props.caps?.images ?? false,
  (text) => say(text, BLOCKED_NOTICE_MS),
  composerDraft.attachments,
);
const preparingFiles = attachments.preparing;
const failedFiles = attachments.failed;
const mention = useMention(draft, () => (props.caps ? props.worktreeId : null));
watch([() => props.mode, acpAgentId, quotaProvider], ([mode, id, provider]) => {
  if (mode === 'session' && id && provider) void ensureModelCatalog();
}, { immediate: true });
const cachedOptions = computed(() => (
  props.mode === 'session' && acpAgentId.value
    ? fallbackConfigOptions(quotaProvider.value, quotaAgent.value?.model ?? props.modelChip, quotaAgent.value?.effort)
    : {}
));
const modelOption = computed(() => props.options.find((option) => option.category === 'Model') ?? cachedOptions.value.modelOption);
const effectiveQuotaModel = computed(() => {
  const option = modelOption.value;
  return option?.choices.find(choice => choice.value === option.current)?.name || option?.current || quotaAgent.value?.model || props.modelChip;
});
async function handOffQuotaFocus() {
  const previous = document.activeElement;
  if (!quotaChip.value?.closeForHandoff()) return;
  await new Promise<void>(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve())));
  if (document.activeElement !== document.body && document.activeElement !== previous) return;
  if ((quotaPlacement.value === 'meter' || toolsOpen.value) && quotaChip.value?.focusTrigger()) return;
  const trigger = more.value?.$el;
  if (trigger?.getClientRects().length) trigger.focus({ preventScroll: true });
  else input.value?.$el.focus({ preventScroll: true });
}
watch([quotaPlacement, quotaProvider, effectiveQuotaModel], handOffQuotaFocus);
const effortOption = computed(() => props.options.find((option) => option.category === 'ThoughtLevel') ?? cachedOptions.value.effortOption);
const orchestratorPlannerOption = computed(() => props.options.find((option) => option.id === 'orchestrator_planner'));
const orchestratorExecutorOption = computed(() => props.options.find((option) => option.id === 'orchestrator_executor'));
let pendingEffort: { model: string; effort: string; timer: ReturnType<typeof setTimeout> } | null = null;
function clearPendingEffort() {
  if (!pendingEffort) return;
  clearTimeout(pendingEffort.timer);
  pendingEffort = null;
}
onBeforeUnmount(clearPendingEffort);
function onPickModelEffort(modelValue: string, effortValue?: string) {
  const option = modelOption.value;
  if (!option) return;
  clearPendingEffort();
  if (effortValue !== undefined) {
    pendingEffort = {
      model: modelValue,
      effort: effortValue,
      timer: setTimeout(clearPendingEffort, 12000),
    };
  }
  emit('option', option.id, modelValue);
}
function onPickEffort(effortValue: string) {
  const option = effortOption.value;
  if (option) emit('option', option.id, effortValue);
}
watch([() => modelOption.value?.current, effortOption], ([currentModel, effOpt]) => {
  if (!pendingEffort || !effOpt || currentModel !== pendingEffort.model) return;
  const target = pendingEffort.effort;
  clearPendingEffort();
  if (effOpt.choices.some((c) => c.value === target) && effOpt.current !== target) {
    emit('option', effOpt.id, target);
  }
});
const optionsPending = computed(() => !!acpAgentId.value && props.caps == null);
const modelFallback = computed(() => [props.modelChip, t(optionsPending.value ? 'chat.quick.optionsPending' : 'chat.quick.modelUnavailable')].filter(Boolean).join(' · '));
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
      const shouldSend = sendAfterDictation && selection?.draft === draft.value && (!props.panelId || activeKey.value === props.panelId);
      insertDictated(text);
      if (shouldSend) void sendDraft();
      return;
    }
    if (props.mode === 'channel') {
      insertDictated(text);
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
    if (props.mode === 'channel') return undefined;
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
const dictating = computed(() => !voice.active.value && talk.holding.value);
const recording = computed(() => dictating.value && talk.ready.value);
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
const showMcp = shallowRef(false);
const hasTools = computed(() => {
  if (modeOption.value || (!phone.value && props.context && !inlineMeters.value)) return true;
  if (phone.value) return diffAvailable.value || showMcp.value;
  return !!acpAgentId.value || !!quotaProvider.value || !!props.mcp.length || (attachInTools.value && !!props.caps) || speechInTools.value;
});
const toolsLabel = computed(() => !phone.value && !inlineMeters.value && (props.context || quotaProvider.value)
  ? [t('chat.quick.controls'), t('chat.quick.sessionMeters')].join(' · ') : t('chat.quick.controls'));

async function showToolsFor(action: SlashAction) {
  showMcp.value = action === 'mcp';
  if (phone.value && (action === 'mode' || action === 'mcp')) {
    phoneEditing.value = true;
    await nextTick();
  }
  const inTools = action === 'mcp' || action === 'mode' || (action === 'usage' && quotaPlacement.value !== 'meter');
  if (!inTools || toolsPanel.value || !more.value) return;
  const anchor = more.value.$el;
  toolsPopover.value?.show(new Event('click'), anchor);
  await nextTick();
  await nextTick();
}

function toggleTools(event: MouseEvent | TouchEvent) {
  focusOnToolsShow = !toolsOpen.value;
  toolsPopover.value?.toggle(event);
}

async function openedTools() {
  toolsOpen.value = true;
  if (!focusOnToolsShow) return;
  focusOnToolsShow = false;
  await nextTick();
  await nextTick();
  const panel = toolsPanel.value;
  if (!toolsOpen.value || !panel) return;
  const first = [...panel.querySelectorAll<HTMLElement>('button, a[href], input, select, textarea, [tabindex]')]
    .find(el => el.tabIndex >= 0 && !el.matches(':disabled, [aria-disabled=true]') && el.getClientRects().length > 0);
  (first ?? panel).focus({ preventScroll: true });
}

function closedTools() {
  showMcp.value = false;
  toolsOpen.value = false;
  focusOnToolsShow = false;
}

function closeTools() {
  toolsPopover.value?.hide();
  more.value?.$el.focus({ preventScroll: true });
}

function showQuickDiff() {
  toolsPopover.value?.hide();
  showViewInActivePanel('diff');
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
  return t(talk.downloadingModel.value ? 'voice.issue.downloading' : talk.loadingModel.value ? 'voice.loadingModel' : 'voice.startingMic');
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
const visibleTalkNote = computed(() => (!preparingVoice.value && !capturing.value ? talkNote.value : ''));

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
  focus: 'focus',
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
  if (!key || props.mode === 'channel') return undefined;
  if (key === 'focus') return 'focus';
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

function applyFocusCommand(command: FocusCommand) {
  draft.value = '';
  if (command.kind === 'invalid') {
    say(t('chat.slash.focus.usage'), BLOCKED_NOTICE_MS);
    return;
  }
  const enabled = command.kind === 'toggle' ? toggleChatFocusMode() : setChatFocusMode(command.enabled);
  say(t(enabled ? 'chat.slash.focus.on' : 'chat.slash.focus.off'), NOTICE_MS);
}

async function runAction(action: SlashAction) {
  if (action === 'focus') {
    applyFocusCommand({ kind: 'toggle' });
    return;
  }
  if (action === 'reload') {
    await reload();
    return;
  }
  draft.value = '';
  if (phone.value && action === 'usage' && phoneUsage.value) {
    phoneUsage.value.open();
    return;
  }
  await showToolsFor(action);
  if (action === 'diff' && diffAvailable.value) showViewInActivePanel('diff');
  else if (action === 'mcp') mcpPicker.value?.open();
  else if (action === 'model') modelPicker.value?.open();
  else if (action === 'effort') {
    if (modelPicker.value) modelPicker.value.openEffort();
    else effortPicker.value?.open();
  }
  else if (action === 'mode') modePicker.value?.open();
  else if (action === 'settings') openSettings();
  else if (action === 'config') void agentConfigPanel.value?.open();
  else if (action === 'skills') void extensionsPanel.value?.open('skill');
  else if (action === 'plugins') void extensionsPanel.value?.open('plugin');
  else if (action === 'resume') void resumePicker.value?.open();
  else if (action === 'usage' && !(modelPicker.value?.openUsage() || quotaChip.value?.open())) say(t('chat.subscriptionLimits.notReported'), NOTICE_MS);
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
  if (props.sendDisabled || capturing.value || draftPending.value || preparingFiles.value || failedFiles.value) return;
  const text = promptText.value;
  const focusCommand = props.mode === 'channel' ? null : parseFocusCommand(text);
  if (focusCommand) {
    applyFocusCommand(focusCommand);
    return;
  }
  const isSlashCommand = text.startsWith('/');
  const action = actionOf(isSlashCommand ? text.slice(1) : undefined);
  if (action) {
    await runAction(action);
    return;
  }
  await submitDraft(props.send);
}

async function submitDraft(submit: Submit) {
  const text = promptText.value;
  if (!canSend.value || props.sending || capturing.value || draftPending.value || preparingFiles.value || failedFiles.value) return;
  const selected = attachments.beginSend();
  if (!selected) return;
  const submitted = {
    text: draft.value,
    attachments: selected,
    restoredAttachments: restoredAttachments.value,
  };
  draftPending.value = submitted;
  draft.value = '';
  input.value?.$el.focus({ preventScroll: true });
  let accepted = false;
  try {
    const uploads = submitted.attachments.map(entry => entry.upload);
    let remaining = ATTACH_BUDGET - uploads.reduce((sum, upload) => sum + uploadWeight(upload), 0);
    for (const attachment of submitted.restoredAttachments) {
      const upload = await attachmentUpload(attachment);
      remaining -= uploadWeight(upload);
      if (remaining < 0) break;
      uploads.push(upload);
    }
    if (remaining < 0) {
      say(t('chat.attach.combinedBudget'), BLOCKED_NOTICE_MS);
      return;
    }
    accepted = await submit(text, false, uploads);
    if (accepted) {
      restoredAttachments.value = restoredAttachments.value.filter((attachment) => !submitted.restoredAttachments.includes(attachment));
    }
  } catch (error) {
    say(describeError(error), BLOCKED_NOTICE_MS);
  } finally {
    attachments.finishSend(accepted);
    if (!accepted && submitted.text) draft.value = [submitted.text, draft.value].filter(Boolean).join('\n\n');
    draftPending.value = null;
  }
}

function fill(text: string) {
  draft.value = text;
  void nextTick(() => input.value?.$el.focus());
}

function dictatedDraft(text: string) {
  const current = draft.value;
  const { start, end } = selection?.draft === current ? selection : { start: current.length, end: current.length };
  const before = current.slice(0, start);
  const after = current.slice(end);
  const left = before && !/\s$/.test(before) ? ' ' : '';
  const right = after && !/^\s/.test(after) ? ' ' : '';
  const insertion = left + text + right;
  return { text: before + insertion + after, start, end, insertion };
}

const presentedDraft = computed(() => dictating.value && talk.transcript.value ? dictatedDraft(talk.transcript.value).text : draft.value);

function editDraft(text: string) {
  if (!dictating.value) draft.value = text;
}

function insertDictated(text: string) {
  const result = dictatedDraft(text);
  const field = input.value?.$el;
  if (field && field.value === draft.value) {
    const direction = field.selectionDirection;
    field.setRangeText(result.insertion, result.start, result.end, 'preserve');
    field.selectionDirection = direction;
  }
  draft.value = result.text;
  if (!sendAfterDictation) say(t('chat.draftRecorded'), NOTICE_MS);
}

function focusDraft(at?: number, end = at, direction?: HTMLTextAreaElement['selectionDirection']) {
  void nextTick(() => {
    const field = input.value?.$el;
    field?.focus();
    if (field && at !== undefined) field.setSelectionRange(at, end ?? at, direction);
  });
}

function restore(texts: readonly string[], restored: readonly AcpAttachment[]) {
  if (texts.length) draft.value = [draft.value, ...texts].filter(Boolean).join('\n\n');
  if (restored.length) restoredAttachments.value = [...restoredAttachments.value, ...restored];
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

const pendingAttachments = attachments.entries;
const pendingRestored = computed(() => restoredAttachments.value.filter((attachment) => !draftPending.value?.restoredAttachments.includes(attachment)));
const isPendingImage = (entry: (typeof pendingAttachments.value)[number]) =>
  entry.state === 'ready' ? 'Image' in entry.upload : 'file' in entry && (entry.file.type.startsWith('image/') || /\.(?:jpe?g|png|gif|webp|heic|heif|avif|bmp)$/i.test(entry.file.name));
function pendingImageIndex(at: number): number | undefined {
  const entry = pendingAttachments.value[at];
  if (!entry || !isPendingImage(entry)) return undefined;
  let count = 0;
  for (let i = 0; i <= at; i++) if (isPendingImage(pendingAttachments.value[i]!)) count++;
  return count;
}
function restoredImageIndex(at: number): number | undefined {
  const attachment = pendingRestored.value[at];
  if (!attachment || !('Image' in attachment)) return undefined;
  let count = pendingAttachments.value.filter(isPendingImage).length;
  for (let i = 0; i <= at; i++) if ('Image' in pendingRestored.value[i]!) count++;
  return count;
}
const promptText = computed(() => (props.mode !== 'session' ? draft.value : stripSpeechFillers(draft.value)).trim());
const canSend = computed(() => !!promptText.value || pendingAttachments.value.some(entry => entry.state === 'ready') || pendingRestored.value.length > 0);
const phoneExpanded = computed(() => phone.value && (phoneEditing.value || canSend.value || toolsOpen.value));
function keepPhoneEditing() { if (phone.value) phoneEditing.value = true; }
function leavePhoneEditing(event: FocusEvent) {
  if (!phone.value || !phoneEditing.value) return;
  if (event.relatedTarget instanceof Node && box.value?.contains(event.relatedTarget)) return;
  void nextTick(() => {
    if (!box.value?.contains(document.activeElement) && !box.value?.querySelector('.inference [aria-expanded=true]') && !toolsOpen.value) phoneEditing.value = false;
  });
}
watch(() => phone.value && phoneEditing.value, (editing, _, cleanup) => {
  if (!editing) return;
  const dismiss = (event: PointerEvent) => {
    if (!(event.target instanceof Element) || box.value?.contains(event.target) || event.target.closest('.p-popover')) return;
    if (!toolsOpen.value && !box.value?.querySelector('.inference [aria-expanded=true]')) phoneEditing.value = false;
  };
  document.addEventListener('pointerdown', dismiss, true);
  cleanup(() => document.removeEventListener('pointerdown', dismiss, true));
});

const filePicker = useTemplateRef<InstanceType<typeof FilePicker>>('filePicker');
function attach(files: File[]) { void attachments.add(files); }

function onPaste(event: ClipboardEvent) {
  if (!props.caps || !event.clipboardData) return;
  const files = clipboardFiles(event.clipboardData);
  if (!files.length) return;
  event.preventDefault();
  attach(files);
}

function onDrop(event: DragEvent) {
  if (props.caps && event.dataTransfer?.files.length) attach(Array.from(event.dataTransfer.files));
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
  const mirror = skillMirror.value;
  if (!mirror) return;
  const field = input.value?.$el;
  if (field) mirror.scrollTop = field.scrollTop;
}

function onDraftCursor(event: Event) {
  const field = event.target as HTMLTextAreaElement;
  caret.value = field.selectionStart === field.selectionEnd ? field.selectionStart : null;
  if (skillMirror.value) void nextTick(syncSkillMirror);
}

watch([input, skillMirror], ([component, mirror], _, onCleanup) => {
  const field = component?.$el;
  if (!field || !mirror) return;
  const observer = new ResizeObserver(() => {
    const width = field.clientWidth;
    if (width) inputWidth.value = width;
    syncSkillMirror();
  });
  observer.observe(field);
  onCleanup(() => {
    observer.disconnect();
    inputWidth.value = 0;
  });
}, { flush: 'post' });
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
  if ('acpAgent' in source) {
    emit('requestCommands');
    const extensions = await acpGetExtensions(source.acpAgent).catch(() => []);
    if (run === commandsRun) enabledSkills.value = new Set(extensions.filter(row => row.kind === 'skill' && row.enabled).map(row => row.name.toLowerCase()));
  } else {
    const found = await listSlashCommands(source).catch(() => []);
    if (run === commandsRun) externalCommands.value = found;
  }
}

watch([acpAgentId, () => props.slashSource?.harness, () => props.slashSource?.cwd], () => {
  commandsRun++;
  externalCommands.value = [];
  enabledSkills.value = new Set();
  if (/(?:^|\s)\//.test(draft.value)) void loadCommands();
});
watch(() => /(?:^|\s)\//.test(draft.value), (hasSlash) => {
  if (hasSlash) void loadCommands();
});

watch([slashQuery, mention.query], ([slash, mentioned]) => {
  if (slash === null && mentioned === null) dismissed.value = false;
});

watch([popupItems, slashQuery, mention.query], ([items, slash, file], [previous, oldSlash, oldFile]) => {
  const selected = slash === oldSlash && file === oldFile ? previous[active.value]?.key : undefined;
  active.value = Math.max(0, items.findIndex(item => item.key === selected));
});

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
  if (phone.value && event.key === 'Enter') {
    event.stopPropagation();
    return;
  }
  if (dictating.value && event.key === 'Enter' && !event.shiftKey && !event.isComposing) {
    event.preventDefault();
    event.stopPropagation();
    if (!event.repeat && recording.value && !props.sendDisabled) {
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
  say(t(secure ? 'chat.talkUnavailable' : 'chat.talkNeedsHttps'), BLOCKED_NOTICE_MS);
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
    focusDraft(selection?.start, selection?.end, selection?.direction);
    return;
  }
  const field = input.value?.$el;
  selection = { draft: draft.value, start: field?.selectionStart ?? draft.value.length, end: field?.selectionEnd ?? draft.value.length, direction: field?.selectionDirection ?? 'none' };
  dismissNotice();
  releaseWake = claimVoiceMic(releaseCapture);
  talk.hold();
}

function stopAndSendDictation() {
  if (!recording.value && !talk.recognising.value) return;
  sendAfterDictation = true;
  talk.letGo();
}

function cancelPreparation() {
  const model = talk.downloadingModel.value;
  if (voice.active.value) endVoice();
  else discardRecording();
  if (model) void cancelVoiceDownload(model).catch(() => say(t(ISSUES.failed), NOTICE_MS));
}

function discardRecording() {
  const at = selection?.start;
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
  dismissNotice();
  releaseWake = claimVoiceMic(releaseCapture);
  voice.start();
  void nextTick(() => recordStrip.value?.focusStop());
}

const recordStrip = useTemplateRef<InstanceType<typeof VoiceModeStrip>>('recordStrip');
watch(recording, (active) => {
  if (!active) return;
  recordingFrom.value = Date.now();
  if (phone.value) void nextTick(() => recordStrip.value?.focusStop());
  else focusDraft(selection?.end);
});
const composerActive = shallowRef(true);
watch([() => props.panelId, composerActive], ([id, active], [previous], cleanup) => {
  if (previous && previous !== id) releaseCapture();
  if (id && active && props.mode !== 'text') cleanup(registerChatVoice(id, { dictate: toggleDictation, converse: toggleVoice, toggleMute: voice.toggleMute }));
}, { immediate: true, flush: 'sync' });
watch(activeKey, (key) => {
  if (!props.panelId || key === props.panelId) return;
  toolsPopover.value?.hide();
  phoneEditing.value = false;
  if (voice.active.value) endVoice();
});
function releaseCapture() {
  if (voice.active.value) endVoice();
  talk.stopListening();
  finishCapture();
}
onBeforeUnmount(releaseCapture);
onActivated(() => { composerActive.value = true; });
onDeactivated(() => {
  composerActive.value = false;
  dismissNotice();
  releaseCapture();
});
</script>

<template>
  <form class="composer" data-testid="chat-composer" :data-phone="phone || undefined" @submit.prevent="sendDraft">
    <PhoneSessionUsage v-if="phone && mode === 'session'" ref="phoneUsage"
      :key="acpAgentId ?? quotaProvider ?? ''" :context="context" :model="effectiveQuotaModel ?? ''" :model-id="modelOption?.current"
      :provider="quotaProvider" :limits="quotaWindows" :expired-limits="expiredQuotaWindows" :remote="!isDesktop" />
    <div ref="box" class="box" :style="phone ? undefined : resize.style.value" @focusout="leavePhoneEditing" @dragover.prevent @drop.prevent="onDrop">
      <span class="talk-note-live" role="status" aria-live="polite" aria-atomic="true">{{ visibleTalkNote }}</span>
      <Transition name="talk-note">
        <VButton
          v-if="visibleTalkNote"
          type="button"
          severity="secondary"
          outlined
          size="small"
          class="talk-note"
          data-testid="chat-talk-note"
          :aria-label="`${visibleTalkNote}. ${t('common.close')}`"
          @click="dismissNotice"
        >
          <span>{{ visibleTalkNote }}</span>
          <X :size="12" class="talk-note-close" aria-hidden="true" />
        </VButton>
      </Transition>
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
      <VoiceModeStrip v-if="preparingVoice" ref="recordStrip" mode="prepare" :status="preparationStatus" :progress="download && !download.verifying ? download.percent : null" @discard="cancelPreparation" />
      <VoiceModeStrip v-else-if="recording" ref="recordStrip" mode="record" :status="talkNote" :elapsed="elapsed" :can-send="mode !== 'text' && !sendDisabled" :interim="phone ? talk.transcript.value : undefined" @stop="toggleDictation" @send="stopAndSendDictation" @discard="discardRecording" />
      <VoiceModeStrip v-else-if="voice.active.value" ref="recordStrip" mode="live" :phase="voice.phase.value" :status="voiceStatus" :listening="listening" :muted="voice.muted.value" :interim="talk.transcript.value" @mute="voice.toggleMute" @discard="endVoiceToDraft" @stop="voice.skipSpeech" />
      <VoiceModeStrip v-else-if="talk.recognising.value" mode="prepare" :status="talkNote" :interim="phone ? talk.transcript.value : undefined" @discard="discardRecording" />
      <ul v-if="slashOpen && !capturing" :id="listId" ref="slashList" class="slash" role="listbox" :aria-label="t(popupKind === 'mention' ? 'chat.mention.list' : 'chat.slash.list')" :data-testid="popupKind === 'mention' ? 'chat-mention-list' : 'chat-slash-list'">
        <li v-for="(item, index) in popupItems" :id="`${listId}-${index}`" :key="item.key" class="slash-item" role="option" :aria-selected="index === active" :data-name="item.key" :data-testid="popupKind === 'mention' ? 'chat-mention-item' : 'chat-slash-item'" @pointerdown.prevent @click="pickItem(item)">
          <span class="slash-name" :class="{ 'vr-truncate': popupKind === 'mention' }">{{ item.label }}</span>
          <span v-if="item.description" v-tooltip="item.description" class="slash-description vr-truncate">{{ item.description }}</span>
        </li>
      </ul>
      <FilePicker ref="filePicker" @pick="attach" />
      <div v-if="pendingAttachments.length || pendingRestored.length" class="attachment-area" data-testid="chat-pending-attachments">
        <div v-if="preparingFiles || failedFiles || pendingAttachments.length + pendingRestored.length > 1" class="attachment-summary" role="status" data-testid="chat-attachment-count">
          {{ t('chat.attach.readyCount', { ready: pendingAttachments.filter(entry => entry.state === 'ready').length + pendingRestored.length, total: pendingAttachments.length + pendingRestored.length }) }}
          <span v-if="preparingFiles">· {{ t('chat.attach.preparing') }}</span>
        </div>
        <div class="quotes attachment-list">
        <AttachmentChip v-for="(entry, index) in pendingAttachments" :key="entry.id"
          :index="pendingImageIndex(index)"
          :label="attachments.label(entry)"
          :src="entry.state === 'ready' ? uploadSrc(entry.upload) : undefined"
          :optimized="entry.state === 'ready' && entry.optimized"
          :issue="entry.state === 'ready' ? undefined : entry.state === 'preparing' ? { state: 'preparing' } : { state: 'failed', message: attachments.error(entry), retryable: entry.reason === 'overBudget' || entry.reason === 'unreadableImage' }"
          removable @remove="attachments.remove(entry.id)" @retry="attachments.retry(entry.id)" />
        <AttachmentChip v-for="(attachment, index) in pendingRestored" :key="'restored:' + index" :index="restoredImageIndex(index)" :label="attachmentName(attachment)" removable @remove="restoredAttachments = restoredAttachments.filter((entry) => entry !== attachment)" />
        </div>
        <p v-if="failedFiles" role="status" class="attachment-summary attachment-failed">{{ t('chat.attach.resolveFailed') }}</p>
      </div>
      <div v-if="quotes.length" class="quotes" data-testid="chat-quotes">
        <span v-for="quote in quotes" :key="quote.label" class="quote" data-testid="chat-quote">
          <VButton class="quote-open" size="small" text severity="secondary" :aria-expanded="quotePreview?.label === quote.label" :aria-controls="quotePreview?.label === quote.label ? quotePreviewId : undefined" :aria-label="t('agents.sessionView.chatQuotePreview', { label: quote.label })" data-testid="chat-quote-open" @click="toggleQuotePreview(quote, $event)" @keydown.esc.stop="closeQuotePreview">
            <ChevronDown :size="14" aria-hidden="true" />
            <span class="quote-name vr-truncate">{{ quote.label }}</span>
          </VButton>
          <VIconButton class="unquote" :label="t('agents.sessionView.chatQuoteRemove', { label: quote.label })" data-testid="chat-quote-remove" @click="removeQuote(quote.label)">
            <template #icon><X :size="12" /></template>
          </VIconButton>
        </span>
      </div>
      <pre v-if="quotePreview" :id="quotePreviewId" class="quote-preview" tabindex="0" role="region" :aria-label="t('agents.sessionView.chatQuotePreview', { label: quotePreview.label })" data-testid="chat-quote-preview" @keydown.esc.stop.prevent="closeQuotePreview">{{ quotePreview.text }}</pre>
      <div v-show="!phone || !dictating" class="composer-controls" :data-expanded="phoneExpanded || undefined">
      <div class="field">
        <div v-if="!recording && showSkillMirror" ref="skillMirror" class="skill-mirror" :style="{ width: inputWidth ? inputWidth + 'px' : '100%' }" aria-hidden="true">
          <template v-for="(part, index) in promptParts" :key="index"><mark v-if="part.skill || part.command" :class="{ command: part.command }" :data-testid="part.command ? 'chat-prompt-command' : 'chat-prompt-skill'">{{ part.text }}</mark><template v-else>{{ part.text }}</template></template>{{ draft.endsWith('\n') ? '\u200b' : '' }}
        </div>
        <VTextarea
          :id="inputId"
          :readonly="dictating"
          :enterkeyhint="phone ? 'enter' : undefined"
          ref="input"
          :model-value="presentedDraft"
          @update:model-value="editDraft"
          class="input"
          rows="1"
          :placeholder="shownSuggestion ? '' : inputLabel ?? t(quotes.length ? 'agents.sessionView.chatPlaceholderQuoted' : 'agents.sessionView.chatPlaceholder')"
          :aria-label="inputLabel ?? t('agents.sessionView.chatPlaceholder')"
          role="combobox"
          aria-autocomplete="list"
          :aria-expanded="slashOpen"
          :aria-controls="slashOpen ? listId : undefined"
          :aria-activedescendant="activeId"
          :data-skill-highlight="showSkillMirror || undefined"
          data-testid="chat-input"
          @focus="keepPhoneEditing"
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
          <span class="ghost-text vr-truncate">{{ shownSuggestion }}</span>
          <VButton v-tooltip="t('agents.sessionView.chatSuggestion')" class="keycap" :label="t('chat.tabKey')" text severity="secondary" size="small" tabindex="-1" @click="acceptSuggestion" />
        </div>
      </div>
      <div class="foot">
        <slot name="secondary" :submit="submitDraft" :disabled="!canSend || sending || capturing || !!draftPending" />
        <div v-if="mode === 'session'" class="foot-settings">
          <Teleport :to="toolsPanel ?? 'body'" :disabled="!attachInTools || !toolsPanel">
            <VButton v-if="caps" v-show="!attachInTools || toolsPanel" class="attach vr-compact-icon" text severity="secondary" size="small"
              :label="attachInTools ? t('chat.attach.button') : undefined" :aria-label="t('chat.attach.button')" data-testid="chat-attach" @pointerdown="phone && $event.preventDefault()" @click="filePicker?.open()">
              <template #icon><Plus :size="phone ? 18 : 14" /></template>
            </VButton>
          </Teleport>
          <div v-if="modelOption || modelChip || effortOption || optionsPending" v-show="!phone || phoneExpanded" class="inference" role="group"
            :aria-label="t('chat.quick.inferenceSettings')" data-testid="chat-inference-controls">
            <template v-if="modelOption">
              <div class="model-slot">
                <ModelUsagePicker
                  ref="modelPicker"
                  :model-option="modelOption"
                  :effort-option="effortOption"
                  :orchestrator-planner-option="orchestratorPlannerOption"
                  :orchestrator-executor-option="orchestratorExecutorOption"
                  :provider="quotaProvider"
                  :provider-label="quotaAgent?.acp_provider || quotaAgent?.kind"
                  :limits="phone ? [] : quotaWindows"
                  :phone="phone"
                  :narrow="width > 0 && width < 400"
                  @pick-model-effort="onPickModelEffort"
                  @pick-effort="onPickEffort"
                  @pick-option="(id, value) => emit('option', id, value)"
                />
              </div>
            </template>
            <template v-else>
              <div v-if="modelChip || optionsPending" class="model-slot">
                <VButton type="button" class="unavailable-option" size="small" text severity="secondary" aria-disabled="true"
                  v-tooltip="modelFallback" :aria-label="modelFallback" data-testid="chat-model">
                  <span>{{ modelChip || t('agents.launchChoice.model') }}</span>
                </VButton>
              </div>
              <div v-if="effortOption || optionsPending" class="effort-slot">
                <OptionPicker v-if="effortOption" ref="effortPicker" :option="effortOption" :phone="phone || width < 340" kind="effort" @pick="(id, value) => emit('option', id, value)" />
                <VButton v-else type="button" class="unavailable-option" size="small" text severity="secondary" aria-disabled="true"
                  v-tooltip="t('chat.quick.optionsPending')" :aria-label="t('agents.launchChoice.effort') + ' · ' + t('chat.quick.optionsPending')" data-testid="chat-effort">
                  <span>{{ t('agents.launchChoice.effort') }}</span>
                </VButton>
              </div>
            </template>
          </div>
          <Teleport :to="toolsPanel ?? 'body'" :disabled="!toolsPanel">
            <div v-if="modeOption" v-show="toolsPanel" class="permission">
              <OptionPicker ref="modePicker" :option="modeOption" kind="mode" @pick="(id, value) => emit('option', id, value)" />
            </div>
          </Teleport>
        </div>
        <Teleport :to="toolsPanel ?? 'body'" :disabled="!toolsPanel">
          <div v-show="toolsPanel" class="session-tools">
            <CodexProfilePicker v-if="acpAgentId" :key="acpAgentId" :agent-id="acpAgentId" :sending="sending" />
            <Teleport :to="quotaTelemetry ?? 'body'" :disabled="quotaPlacement !== 'meter' || !quotaTelemetry">
              <SubscriptionLimitChip
                v-if="mode === 'session' && !phone"
                ref="quotaChip"
                :provider="quotaProvider"
                :model="effectiveQuotaModel"
                :placement="quotaPlacement"
                :view="limitsView"
                :icon-only="!!modelOption && quotaPlacement === 'meter'"
                :external-details="!!modelOption && quotaPlacement === 'meter'"
                @open-details="modelPicker?.openUsage()"
              />
            </Teleport>
            <div v-if="mcp.length && refreshMcp && controlMcp && (!phone || showMcp)" class="session-meta">
              <McpPicker ref="mcpPicker" :servers="mcp" :manage="caps?.mcp === 'toggle'" :refresh="refreshMcp" :control="controlMcp" />
            </div>
          </div>
        </Teleport>
        <ExtensionsPanel v-if="acpAgentId" ref="extensionsPanel" :agent-id="acpAgentId" />
        <AgentConfigPanel v-if="acpAgentId" ref="agentConfigPanel" :agent-id="acpAgentId" />
        <ResumePicker v-if="mode === 'session'" ref="resumePicker" :worktree-id="worktreeId" />
        <div class="foot-exec">
          <div v-if="inlineMeters && (context || modelOption || quotaPlacement === 'meter')" class="telemetry" :data-context="context || modelOption ? true : undefined"
            role="group" :aria-label="t('chat.quick.sessionMeters')" data-testid="composer-meters">
            <ContextMeter v-if="context || modelOption" :fill="context" interactive :icon-only="!!modelOption" />
            <div v-if="quotaPlacement === 'meter'" ref="quotaTelemetry" class="quota-slot"></div>
          </div>
          <div class="tail">
            <span v-if="draftPending" class="send-feedback" role="status" data-testid="chat-pending-send">{{ t('chat.sending') }}</span>
            <VIconButton v-if="mode === 'session' && hasTools" v-show="!phone || phoneExpanded" ref="more" class="more vr-compact-icon" :label="toolsLabel" aria-haspopup="dialog" :aria-expanded="toolsOpen" data-testid="chat-quick-more"
              @touchstart="phone && $event.preventDefault()" @touchend="phone && toggleTools($event)" @mousedown="phone && $event.preventDefault()" @click="toggleTools">
              <template #icon><Ellipsis :size="16" /></template>
            </VIconButton>
            <ChatToolsOverlay v-if="mode === 'session'" ref="toolsPopover" :label="t('chat.quick.controls')" @show="openedTools" @hide="closedTools">
              <div ref="toolsPanel" class="tools-panel" tabindex="-1" data-testid="chat-tools-panel" @keydown.esc.stop.prevent="closeTools">
                <div v-if="!phone && devCompare && quotaPlacement === 'compact' && quotaChip?.hasData" class="limits-compare" role="group" :aria-label="t('chat.quick.compareLimits')" data-testid="quota-view-switch">
                  <VIconButton :tip="t(quotaChip?.matrixShown ? 'chat.quick.summaryView' : 'chat.quick.tableView')" class="vr-compact-icon"
                    :label="t('chat.quick.compareLimits') + ': ' + t(quotaChip?.matrixShown ? 'chat.quick.summaryView' : 'chat.quick.tableView')"
                    :data-view="quotaChip?.matrixShown ? 'table' : 'summary'" data-testid="quota-view-toggle" @click="limitsView = quotaChip?.matrixShown ? 'summary' : 'table'">
                    <template #icon><component :is="quotaChip?.matrixShown ? Layers : Rows2" :size="14" aria-hidden="true" /></template>
                  </VIconButton>
                </div>
                <div v-if="!phone && !inlineMeters && context" class="tools-context">
                  <span>{{ t('chat.quick.context') }}</span>
                  <ContextMeter :fill="context" interactive />
                </div>
                <div v-if="phone && diffAvailable" class="quick-actions">
                  <VButton text severity="secondary" size="small" :label="t('chat.quick.diff')" data-testid="chat-quick-diff" @click="showQuickDiff" />
                </div>
              </div>
            </ChatToolsOverlay>
            <div class="voice-actions">
            <VButton v-if="stop && canSend && !draftPending" v-tooltip="t('agents.sessionView.chatStop')" class="stop-while-editing" text severity="danger"
              :aria-label="t('agents.sessionView.chatStop')" data-testid="chat-stop" @click="stopAgentTurn">
              <template #icon><Square :size="12" fill="currentColor" /></template>
            </VButton>
            <Teleport :to="toolsPanel ?? 'body'" :disabled="!speechInTools || !toolsPanel">
            <div v-show="!speechInTools || toolsPanel" class="speech-actions">
            <VButton v-if="mode !== 'text' && talkBlocked" v-tooltip="t(secure ? 'chat.talkUnavailable' : 'chat.talkNeedsHttps')" class="talk blocked vr-compact-icon" text severity="secondary" rounded size="small" aria-disabled="true" :aria-label="t('chat.talkMode')" :label="speechInTools ? t('chat.dictate') : undefined" data-testid="chat-talk-blocked" @click="explainBlocked">
              <template #icon><Mic :size="14" /></template>
            </VButton>
            <VButton v-else-if="mode !== 'text' && talkNeedsSetup" v-tooltip="t('voice.settings.setup.chatHint')" class="talk blocked vr-compact-icon" text severity="secondary" rounded size="small" :aria-label="t('voice.settings.setup.chatHint')" :label="speechInTools ? t('chat.dictate') : undefined" data-testid="chat-talk-setup" @click="openSettings('voice')">
              <template #icon><Mic :size="14" /></template>
            </VButton>
            <VButton v-else-if="mode !== 'text' && showTalk && !capturing && !voice.active.value" v-tooltip.top="dictateTooltip" class="talk vr-compact-icon" text severity="secondary" size="small" :disabled="capturing || voice.active.value" :aria-label="dictateLabel" :label="speechInTools ? t('chat.dictate') : undefined" data-testid="chat-talk" @click="toggleDictation">
              <template #icon><Mic :size="14" /></template>
            </VButton>
            <SpeechActionButton v-if="mode !== 'text' && showVoice && !capturing && !voice.active.value" :label="liveLabel" :caption="speechInTools ? t('chat.voiceMode') : undefined" data-testid="chat-voice-start" @activate="toggleVoice" />
            </div>
            </Teleport>
            <VButton v-if="stop && !canSend && !draftPending" v-tooltip="t('agents.sessionView.chatStop')" class="send foot-stop" severity="danger" :aria-label="t('agents.sessionView.chatStop')" data-testid="chat-stop" @click="stopAgentTurn">
              <template #icon><Square :size="12" fill="currentColor" /></template>
            </VButton>
            <VButton v-else-if="!phone || canSend || draftPending" class="send" type="submit" :disabled="!canSend || sendDisabled || sending || capturing || preparingFiles || failedFiles || draftPending !== null" :aria-busy="sending || draftPending !== null" :aria-label="t('agents.sessionView.chatSend')" data-testid="chat-send">
              <template #icon><ArrowUp :size="14" /></template>
            </VButton>
            </div>
          </div>
        </div>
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

.composer-controls, .voice-actions { display: contents; }

.composer[data-phone]:has(.phone-usage) { gap: var(--vr-space-1); }

.composer[data-phone] {
  width: auto;
  margin-inline: 0;
  padding: 4px clamp(8px, 3vw, 16px) 12px;
  border-top: 0;
}

.composer[data-phone] .box {
  border-radius: 29px;
  background: color-mix(in srgb, var(--vr-color-text) 5%, var(--vr-theme-composer, var(--vr-color-surface)));
  border-color: transparent;
  box-shadow: var(--vr-phone-shadow);
}
.composer[data-phone] .box:has([data-expanded]) { border-radius: 23px; }
.composer[data-phone] .box:focus-within { border-color: color-mix(in srgb, var(--vr-color-text) 15%, transparent); }
.composer[data-phone] .composer-controls :is(.attach, .talk:not([data-testid='chat-voice-start']), .more):not(.blocked) { color: var(--vr-color-text); }
.composer[data-phone] .composer-controls:not([data-expanded]) :is(.attach, .talk:not([data-testid='chat-voice-start'])) {
  background: color-mix(in srgb, var(--vr-color-text) 7%, transparent);
}
.composer[data-phone] .composer-controls :is(.attach, .talk, .more, [data-testid='chat-send']) :deep(svg) {
  width: 22px;
  height: 22px;
}
.composer[data-phone] .composer-controls[data-expanded] .attach :deep(svg) { width: 25px; height: 25px; }
.composer[data-phone] .inference :deep(.picker-label) { font: 500 max(14px, .94rem)/1.3 var(--vr-font-family); }
.composer[data-phone] .inference :deep(.picker-model .picker-label) { color: var(--vr-color-text); font-weight: 600; }
.composer[data-phone] .inference :deep(.picker-effort .picker-label) { color: var(--vr-color-text-muted); }
.composer[data-phone] .inference :deep(.picker-chevron) { display: none; }
.composer[data-phone] .composer-controls .voice-actions { gap: 4px; }
.composer[data-phone] .composer-controls {
  --phone-action: var(--vr-size-touch);
  position: relative;
  display: grid;
  grid-template-columns: var(--phone-action) minmax(0, 1fr) auto;
  align-items: center;
  column-gap: 2px;
  min-width: 0;
  padding: 5px 6px;
}
.composer[data-phone] .composer-controls:not(:has(.attach)) { grid-template-columns: 0 minmax(0, 1fr) auto; }
.composer[data-phone] .field { grid-area: 1 / 2; }
.composer[data-phone] .foot,
.composer[data-phone] .foot-settings,
.composer[data-phone] .foot-exec,
.composer[data-phone] .tail { display: contents; }
.composer[data-phone] .attach { grid-area: 1 / 1; }
.composer[data-phone] .voice-actions {
  display: flex;
  grid-area: 1 / 3;
  gap: 0;
  align-items: center;
  justify-content: flex-end;
  min-width: 0;
}
.composer[data-phone] .composer-controls[data-expanded] { row-gap: 1px; }
.composer[data-phone] .composer-controls[data-expanded] .field { grid-area: 1 / 1 / 2 / -1; padding-inline-end: calc(var(--phone-action) + 2px); }
.composer[data-phone] .composer-controls[data-expanded]:has(.stop-while-editing) .field { padding-inline-end: calc(2 * var(--phone-action) + 4px); }
.composer[data-phone] .composer-controls[data-expanded] .attach { grid-area: 2 / 1; }
.composer[data-phone] .composer-controls[data-expanded] .voice-actions { grid-area: 2 / 3; }
.composer[data-phone] .inference {
  grid-area: 2 / 2;
  justify-self: start;
  max-width: 100%;
  min-width: 0;
  border-radius: var(--vr-radius-full);
}
.composer[data-phone] .inference :deep(.picker),
.composer[data-phone] .inference :deep(.unavailable-option) { min-height: var(--phone-action); padding-inline: 7px; border-radius: var(--vr-radius-full); }
.composer[data-phone] .model-slot { flex: 1 1 0; min-width: 0; }
.composer[data-phone] .effort-slot { max-width: min(58%, 8em); }
.composer[data-phone] .more { grid-area: 1 / 3; justify-self: end; align-self: start; z-index: 1; }
.composer[data-phone] .stop-while-editing { position: absolute; inset-block-start: 3px; inset-inline-end: calc(4px + var(--phone-action)); z-index: 1; }
.composer[data-phone] .composer-controls :is(.attach, .talk, .more, .send, .stop-while-editing) {
  flex: 0 0 var(--phone-action);
  width: var(--phone-action);
  min-width: var(--phone-action);
  height: var(--phone-action);
  min-height: var(--phone-action);
  padding: 0;
  border-radius: 50%;
}
.composer[data-phone] .composer-controls [data-testid='chat-send']:not(:disabled) {
  color: var(--vr-color-surface);
  background: var(--vr-color-text);
  border-color: transparent;
}
.composer[data-phone] .input,
.composer[data-phone] .skill-mirror {
  min-height: var(--phone-action);
  max-height: min(calc(var(--vr-app-height, 100dvh) * .22), 7.5rem);
  padding: 9px 10px;
  font-family: var(--vr-font-family);
  font-size: max(16px, 1.0625rem);
  line-height: 1.5;
}
.composer[data-phone] .send-feedback { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); }
.composer[data-phone] .slash { max-height: min(320px, calc(var(--vr-app-height, 100dvh) * .4)); }
.composer[data-phone] .quote-preview { max-height: min(160px, calc(var(--vr-app-height, 100dvh) * .22)); }
.composer[data-phone] .quotes {
  max-height: min(calc(var(--vr-app-height, 100dvh) * .18), 6rem);
  overflow-y: auto;
  overscroll-behavior: contain;
  padding-block-start: var(--vr-space-1);
}
.tools-context { display: flex; align-items: center; gap: var(--vr-space-1); color: var(--vr-color-text-muted); grid-column: 1 / -1; grid-row: 3; margin-top: var(--vr-space-1); }
.tools-panel .permission { grid-column: 1 / -1; grid-row: 5; justify-self: start; }
@container voice-composer (width < 400px) {
  .composer[data-phone] .inference :deep(.picker) { gap: 2px; padding-inline: 3px; }
  .composer[data-phone] .inference :deep(.picker-effort) { min-width: var(--vr-size-touch); }
  .composer[data-phone] .inference :deep(.picker-chevron) { width: 9px; height: 9px; }
}

.box {
  container: voice-composer / inline-size;
  position: relative;
  display: flex;
  flex-direction: column;
  --vr-composer-foreground: var(--vr-theme-chat-text, var(--vr-color-text));
  --p-button-text-secondary-color: var(--vr-theme-muted-text, var(--vr-color-text-muted));
  --p-button-text-secondary-hover-background: color-mix(in srgb, var(--vr-composer-foreground) 10%, transparent);
  --p-button-text-secondary-active-background: color-mix(in srgb, var(--vr-composer-foreground) 16%, transparent);
  background: var(--vr-theme-composer, var(--vr-color-surface));
  border: 1px solid var(--vr-theme-border, var(--vr-color-border-strong));
  border-radius: var(--vr-radius-2xl);
}

.box :is(.attach, .talk, .more):not(:disabled):is(:hover, :active) {
  --p-button-text-secondary-color: var(--vr-composer-foreground);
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
  overflow-wrap: anywhere;
  color: var(--vr-color-text);
  font-family: var(--vr-font-mono);
}

.slash-description {
  flex: 1;
  color: var(--vr-color-text-muted);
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

.attachment-summary {
  margin: 0;
  padding: var(--vr-space-2) var(--vr-space-3) 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
  overflow-wrap: anywhere;
}
.attachment-failed { color: var(--vr-color-danger); }
.attachment-list {
  max-height: min(30dvh, 12rem);
  overflow-y: auto;
  overscroll-behavior: contain;
}
.attachment-summary + .attachment-list { padding-block-start: var(--vr-space-1); }
:root[data-vr-viewport='phone'] .attachment-list :deep(.chip) {
  flex: 1 1 100%;
  max-width: 100%;
}
:root[data-vr-viewport='phone'] .attachment-list :deep(.preview-trigger) {
  flex: 1;
  justify-content: flex-start;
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
  font-size: var(--vr-font-size-control);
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
  font-size: var(--vr-font-size-control);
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
  align-items: center;
  gap: var(--vr-space-2);
  min-width: 0;
  padding: var(--vr-space-1) var(--vr-space-2) var(--vr-space-2) 10px;
}

.composer:not([data-phone]) .foot {
  display: flex;
  flex-flow: row nowrap;
  align-items: center;
  gap: var(--vr-space-1);
  padding: var(--vr-space-1) var(--vr-space-2);
}
.composer:not([data-phone]) .foot-settings {
  display: flex;
  flex: 0 1 auto;
  align-items: center;
  flex-wrap: nowrap;
  gap: var(--vr-space-1);
  min-width: 0;
}
.composer:not([data-phone]) .foot-exec { display: contents; }
.composer:not([data-phone]) .inference { max-width: 100%; }
.composer:not([data-phone]) .inference :deep(.picker),
.composer:not([data-phone]) .inference :deep(.unavailable-option) { border-radius: var(--vr-radius-full); }
.composer:not([data-phone]) .model-slot { flex: 1 1 0; min-width: 0; }
.composer:not([data-phone]) .effort-slot { flex: 0 1 auto; max-width: min(60%, 8em); }
.composer:not([data-phone]) .voice-actions,
.composer:not([data-phone]) .speech-actions { display: flex; align-items: center; gap: var(--vr-space-1); }
.composer:not([data-phone]) :is(.send, [data-testid='chat-voice-start']) { border-radius: var(--vr-radius-full); }
.composer:not([data-phone]) [data-testid='chat-send']:not(:disabled) {
  color: var(--vr-color-surface);
  background: var(--vr-color-text);
  border-color: transparent;
}
.composer:not([data-phone]) [data-testid='chat-send']:disabled {
  color: var(--vr-theme-muted-text, var(--vr-color-text-muted));
  background: color-mix(in srgb, var(--vr-composer-foreground) 10%, var(--vr-theme-composer, var(--vr-color-surface)));
  border-color: color-mix(in srgb, var(--vr-composer-foreground) 24%, transparent);
  opacity: 1;
}
.composer[data-phone] .speech-actions { display: contents; }
.tools-panel .attach, .tools-panel .speech-actions { grid-column: 1 / -1; justify-self: start; }
.tools-panel .speech-actions { display: flex; align-items: center; flex-wrap: wrap; gap: var(--vr-space-1); }

@container voice-composer (width < 400px) {
  .composer:not([data-phone]) .foot { padding-inline: var(--vr-space-1); }
  .composer:not([data-phone]) .foot :is(.attach, .talk, .more, .stop-while-editing) {
    width: 24px;
    min-width: 24px;
    height: 24px;
    min-height: 24px;
    padding: 0;
  }
  .composer:not([data-phone]) .inference :deep(.picker) { padding-inline: 5px; gap: 2px; }
  .composer:not([data-phone]) .inference :deep(.picker-chevron) { width: 9px; height: 9px; }
}

.telemetry {
  display: flex;
  flex: 0 0 auto;
  align-items: center;
  flex-wrap: nowrap;
  gap: 0 var(--vr-space-1);
  min-width: 0;
  margin-inline-start: auto;
}
.telemetry .quota-slot { display: contents; }
.telemetry[data-context] :deep(.quota) { padding-inline-start: var(--vr-space-1); border-inline-start: 1px solid color-mix(in srgb, var(--vr-composer-foreground) 24%, transparent); }
@container voice-composer (width < 420px) {
  .telemetry :deep([data-testid='composer-context']) { gap: 0; padding-inline: 3px; }
  .telemetry :deep([data-testid='composer-context'] > strong) { display: none; }
}
.telemetry + .tail { margin-inline-start: 0; }
.telemetry :deep(.glance-values),
.telemetry :deep(.glance-pool) { flex-wrap: nowrap; }
.telemetry :deep(.glance-values:has(.glance-pool:nth-child(2), .glance-entry:nth-child(3), .window[data-tone='info'])) { display: none; }
@container voice-composer (width < 570px) {
  .telemetry :deep(.glance-values) { display: none; }
}
.inference {
  display: inline-flex;
  flex: 0 1 auto;
  align-items: center;
  min-width: 0;
  max-width: min(100%, 22em);
  gap: var(--vr-space-2);
}
.inference :deep(.picker-chevron) { color: var(--vr-color-text-muted); }
.model-slot, .effort-slot { min-width: 0; }
.model-slot { flex: 1 1 auto; }
.effort-slot { flex: 0 0 auto; max-width: 8em; }
.unavailable-option { max-width: 100%; color: var(--vr-color-text-muted); }
.unavailable-option span { overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
.foot-settings, .foot-exec { display: contents; }
@container voice-composer (width < 840px) {
  .foot { gap: var(--vr-space-1); }
  .inference :deep(.picker) { gap: var(--vr-space-1); padding-inline: var(--vr-space-1); }
}

.permission {
  flex: 0 0 auto;
  min-width: 0;
}

.session-tools,
.quick-actions {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  min-width: 0;
}

.session-meta, .session-context { display: inline-flex; align-items: center; gap: var(--vr-space-2); min-width: 0; }

.tools-panel {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto auto;
  align-items: center;
  gap: var(--vr-space-1) var(--vr-space-2);
  width: min(270px, calc(100vw - 3rem));
  max-height: min(64vh, 30rem);
  overflow-y: auto;
  font-size: var(--vr-font-size-sm);
}
.tools-panel .session-tools { display: contents; }
:root[data-vr-viewport='phone'] .tools-panel {
  display: flex;
  flex-wrap: wrap;
  justify-content: space-between;
  width: auto;
  max-height: none;
}
:root[data-vr-viewport='phone'] .tools-panel :deep(.quota) { order: -1; flex-basis: 100%; }
:root[data-vr-viewport='phone'] .tools-panel .quick-actions { order: 1; flex-basis: 100%; }
:root[data-vr-viewport='phone'] .quick-actions > button {
  flex: 1 1 auto;
  background: var(--vr-color-surface-muted);
  border-radius: var(--vr-radius-full);
  color: var(--vr-color-text);
}
.tools-panel :deep([data-testid="chat-codex-profile"]) { grid-column: 1 / -1; grid-row: 1; max-width: 100%; }
.tools-panel :deep(.quota) { grid-area: 2 / 1 / auto / -1; }
.tools-panel .session-meta { grid-row: 4; grid-column: 1 / 3; justify-content: flex-start; }
.tools-panel .meta-label { font-size: var(--vr-font-size-xs); color: var(--vr-color-text-subtle); }
.tools-panel .session-context { gap: var(--vr-space-1); }
.tools-panel .limits-compare { grid-row: 4; grid-column: 3; display: flex; justify-content: flex-end; gap: var(--vr-space-1); }
.tools-panel .limits-compare :deep(button) { font-size: var(--vr-font-size-xs); min-height: 1.65em; height: auto; padding: 0 var(--vr-space-2); color: var(--vr-color-text-muted); }
.tools-panel .quick-actions { grid-row: 6; grid-column: 1 / -1; flex-wrap: wrap; }
.more {
  flex: none;
}

.tail {
  display: flex;
  flex: none;
  align-items: center;
  gap: var(--vr-space-2);
  margin-inline-start: auto;
}

.send-feedback {
  position: absolute;
  width: 1px;
  height: 1px;
  overflow: hidden;
  clip-path: inset(50%);
}

.attach,
.talk {
  flex: none;
}

.send {
  flex: none;
}

.talk.blocked {
  opacity: 0.78;
}

.talk[aria-pressed='true'] {
  color: var(--vr-color-focus);
  background: var(--vr-color-nav-active);
}

@container voice-composer (width < 430px) {
  .foot,
  .tail {
    gap: var(--vr-space-1);
  }

  .foot {
    padding-inline: var(--vr-space-1);
  }

  .permission {
    flex-shrink: 1;
  }
}

.talk-note-live {
  position: absolute;
  width: 1px;
  height: 1px;
  overflow: hidden;
  clip-path: inset(50%);
  white-space: nowrap;
}

.box .talk-note {
  position: absolute;
  inset-block-end: calc(100% + var(--vr-space-1));
  inset-inline-end: 0;
  z-index: 3;
  display: inline-flex;
  align-items: center;
  gap: var(--vr-space-1);
  max-width: min(100%, 36ch);
  min-width: 0;
  min-height: 32px;
  margin: 0;
  padding: var(--vr-space-1) var(--vr-space-3);
  font-family: inherit;
  font-size: var(--vr-font-size-xs);
  line-height: 1.35;
  text-align: start;
  white-space: normal;
  color: var(--vr-color-surface-raised-text, var(--vr-color-text));
  background: var(--vr-color-surface-raised);
  border: 1px solid var(--vr-color-border-strong);
  border-radius: var(--vr-radius-lg);
  box-shadow: var(--vr-shadow-popover);
  overflow-wrap: anywhere;
  transform-origin: right bottom;
}

.box .talk-note::after {
  content: '';
  position: absolute;
  inset: -6px -4px;
}

.box .talk-note:hover {
  color: var(--vr-color-surface-raised-text, var(--vr-color-text));
  background: color-mix(in srgb, var(--vr-color-text) 6%, var(--vr-color-surface-raised));
  border-color: var(--vr-color-border-strong);
}

.talk-note-close {
  flex: none;
  color: var(--vr-color-text-muted);
}

.composer[data-phone] .talk-note {
  inset-inline-end: calc(var(--vr-size-touch) + var(--vr-space-3));
  max-width: calc(100% - var(--vr-size-touch) - var(--vr-space-4));
}

.talk-note-enter-active {
  transition:
    opacity var(--vr-motion-overlay-in) var(--vr-motion-ease-emphasized),
    transform var(--vr-motion-overlay-in) var(--vr-motion-ease-emphasized);
}

.talk-note-leave-active {
  transition:
    opacity var(--vr-motion-overlay-out) var(--vr-motion-ease-accelerate),
    transform var(--vr-motion-overlay-out) var(--vr-motion-ease-accelerate);
}

.talk-note-enter-from,
.talk-note-leave-to {
  opacity: 0;
  transform: translateY(4px) scale(0.95);
}

.talk-note[data-cancelling] {
  color: var(--vr-color-danger);
}
</style>
