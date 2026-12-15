<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, shallowRef, useId, useTemplateRef, watch } from 'vue';
import { isDesktop } from '../../../bridge';
import { ArrowUp, ChevronDown, Ellipsis, Mic, Paperclip, Radio, Square, X } from '../../../shared/ui/icons';
import { VButton, VMenu, VProgressBar, VSelectButton, VTextarea, useIsPhone, vTooltip } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import type { PlainKey } from '../../../shared/lib/i18n/translate';
import { speechLang, useHoldToTalk, type HoldToTalkIssue } from '../../../shared/lib/dictation';
import { cancelVoiceDownload, inlineVoiceDownload, voiceDownload, voiceSetup } from '../../../shared/lib/nativeVoice';
import { acpReload, AttachmentChip, ContextMeter, describeError, listSlashCommands, matchSlashCommands, uploadName, uploadSrc, useBerth, type AcpAttachmentUpload, type AcpChatCaps, type AcpConfigOption, type AcpMcpAction, type AcpMcpServer, type ContextFill, type PromptQuote, type SlashAction, type SlashCommand, type SlashSource, type TranscriptMessage, useAttachments } from '../../../entities/session';
import { useDock } from '../../../shared/model/dock';
import { openSettings } from '../../../shared/model/nav';
import { isAvailable, showViewInActivePanel } from '../../../features/session-view-switch';
import { useMention } from '../model/useMention';
import { useVoiceLoop } from '../model/useVoiceLoop';
import OptionPicker from './OptionPicker.vue';
import McpPicker from './McpPicker.vue';
import ExtensionsPanel from './ExtensionsPanel.vue';
import AgentConfigPanel from './AgentConfigPanel.vue';
import ResumePicker from './ResumePicker.vue';

const NOTICE_MS = 3000;
const BLOCKED_NOTICE_MS = 8000;
const WAVE_BARS = [10, 22, 34, 18, 40, 26, 14, 30, 20, 8];

const SLASH_QUERY = /^\/(\S*)$/;

type PopupItem = { key: string; label: string; description: string };

const props = defineProps<{ messages: TranscriptMessage[]; suggestion: string | null; modelChip: string; sending: boolean; slashSource: SlashSource | null; stop: (() => Promise<void>) | null; send: (text: string, spoken: boolean, uploads?: AcpAttachmentUpload[]) => Promise<boolean>; quotes: readonly PromptQuote[]; caps: AcpChatCaps | null; options: readonly AcpConfigOption[]; mcp: readonly AcpMcpServer[]; refreshMcp: () => Promise<void>; controlMcp: (server: string, action: AcpMcpAction) => Promise<void>; worktreeId: string | null; context: ContextFill | null }>();
const emit = defineEmits<{ unquote: [label: string]; option: [id: string, value: string] }>();

const phone = useIsPhone();
const draft = shallowRef('');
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
const slashList = useTemplateRef<HTMLElement>('slashList');
const modelPicker = useTemplateRef<InstanceType<typeof OptionPicker>>('modelPicker');
const effortPicker = useTemplateRef<InstanceType<typeof OptionPicker>>('effortPicker');
const modePicker = useTemplateRef<InstanceType<typeof OptionPicker>>('modePicker');
const mcpPicker = useTemplateRef<InstanceType<typeof McpPicker>>('mcpPicker');
const extensionsPanel = useTemplateRef<InstanceType<typeof ExtensionsPanel>>('extensionsPanel');
const agentConfigPanel = useTemplateRef<InstanceType<typeof AgentConfigPanel>>('agentConfigPanel');
const resumePicker = useTemplateRef<InstanceType<typeof ResumePicker>>('resumePicker');
const acpAgentId = computed(() => (props.slashSource && 'acpAgent' in props.slashSource ? props.slashSource.acpAgent : null));
const listId = useId();
const commands = shallowRef<SlashCommand[]>([]);
const dismissed = shallowRef(false);
const active = shallowRef(0);
let commandsRun = 0;
const notice = shallowRef('');
const typing = shallowRef(false);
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
});
const talk = useHoldToTalk({
  onSend: async (text) => {
    if (!voice.active.value) {
      insertDictated(text);
      return;
    }
    voice.sent();
    if (!(await props.send(text, true))) voice.unsent();
  },
  onSpeech: () => voice.onSpeech(),
  onSettled: () => voice.onSettled(),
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
  draftContext: draftContextForVoice,
  onCleanupNotice: (reason) => say(t('voice.cleanupSkipped', { reason }), NOTICE_MS),
  onIssue: (issue, errorMessage) => {
    if (voice.active.value && issue !== 'short' && issue !== 'empty') voice.end();
    say(issue === 'failed' && errorMessage ? errorMessage : t(ISSUES[issue]), NOTICE_MS);
  },
});

const secure = isDesktop || window.isSecureContext;
const showTalk = computed(() => talk.supported && secure);
const talkBlocked = computed(() => !isDesktop && !showTalk.value);
const talkNeedsSetup = computed(() => isDesktop && !showTalk.value && voiceSetup.value?.platformSupported === true);
const showVoice = computed(() => phone.value && showTalk.value && voice.supported);
const talkPanel = computed(() => phone.value && showTalk.value && !typing.value);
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
const shownSuggestion = computed(() => (draft.value || props.suggestion === hiddenSuggestion.value ? null : props.suggestion));
const preparingVoice = computed(() => talk.holding.value && !talk.ready.value);
watch(talk.downloadingModel, (current, previous) => {
  if (current || inlineVoiceDownload.value === previous) inlineVoiceDownload.value = current;
}, { flush: 'sync' });
const activeDownload = computed(() => {
  const running = voiceDownload.value;
  return running?.role === 'dictation' && running.id === talk.downloadingModel.value ? running : null;
});
const preparationStatus = computed(() => {
  const dl = activeDownload.value;
  if (dl) return dl.verifying ? t('voice.verifying', { name: dl.name }) : t('voice.downloading', { name: dl.name, percent: dl.percent, total: dl.totalMb });
  return t(talk.downloadingModel.value ? 'voice.issue.downloading' : 'voice.loadingModel');
});
function cancelPreparation() {
  const download = activeDownload.value;
  if (voice.active.value) voice.end();
  else talk.stopListening();
  if (download) void cancelVoiceDownload(download.id).catch(failVoiceCancellation);
}
function failVoiceCancellation() {
  say(t(ISSUES.failed), NOTICE_MS);
}
const listening = computed(() => voice.active.value && voice.phase.value === 'listen' && !voice.muted.value && talk.ready.value);
const voiceStatus = computed(() => {
  if (voice.phase.value === 'wait') return t('agents.sessionView.chatVoiceWaiting');
  if (voice.phase.value === 'speak') return t('agents.sessionView.chatVoiceSpeaking');
  if (voice.muted.value) return t('agents.sessionView.chatVoiceMuted');
  return talk.transcript.value ? t('chat.heard', { text: talk.transcript.value }) : t('agents.sessionView.chatVoiceListening');
});
const talkNote = computed(() => {

  if (talk.holding.value) return `${talk.transcript.value || t('agents.sessionView.chatTalkListening')} ${t('agents.sessionView.chatTalkHint')}`;
  if (talk.recognising.value) return t('voice.recognising');
  return notice.value;
});

watch(
  () => props.messages,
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
  const submittedDraft = draft.value;
  const text = submittedDraft.trim();
  const isSlashCommand = text.startsWith('/');
  const action = actionOf(isSlashCommand ? text.slice(1) : undefined);
  if (action) {
    await runAction(action);
    return;
  }
  const uploads = attachments.uploads.value;
  if ((!text && !uploads.length) || props.sending) return;
  if (isSlashCommand) draft.value = '';
  if (!(await props.send(text, false, uploads))) {
    if (isSlashCommand && !draft.value) draft.value = submittedDraft;
    return;
  }
  if (!isSlashCommand && draft.value === submittedDraft) draft.value = '';
  attachments.clear();
}

function fill(text: string) {
  draft.value = text;
  void nextTick(() => input.value?.$el.focus());
}

function insertDictated(text: string) {
  if (phone.value) typing.value = true;
  fill(draft.value.trim() ? `${draft.value.trimEnd()} ${text}` : text);
}

function restore(texts: string[]) {
  const joined = texts.join('\n\n');
  fill(draft.value.trim() ? `${draft.value.trimEnd()}\n\n${joined}` : joined);
}

defineExpose({ fill, restore, focus: () => input.value?.$el.focus(), notify: (text: string) => say(text, BLOCKED_NOTICE_MS) });

const canSend = computed(() => !!draft.value.trim() || attachments.pending.value.length > 0);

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

const slashQuery = computed(() => SLASH_QUERY.exec(draft.value)?.[1] ?? null);
const visibleCommands = computed(() => commands.value.filter((command) => (command.action !== 'diff' || diffAvailable.value) && (command.action !== 'mcp' || props.mcp.length > 0)));
const slashItems = computed<PopupItem[]>(() => (slashQuery.value === null ? [] : matchSlashCommands(visibleCommands.value, slashQuery.value).map((command) => ({ key: command.name, label: `/${command.name}`, description: command.description }))));
const mentionItems = computed<PopupItem[]>(() => mention.files.value.map((path) => ({ key: path, label: path, description: '' })));
const popupKind = computed(() => (dismissed.value ? null : slashItems.value.length ? 'slash' : mentionItems.value.length ? 'mention' : null));
const popupItems = computed(() => (popupKind.value === 'slash' ? slashItems.value : popupKind.value === 'mention' ? mentionItems.value : []));
const slashOpen = computed(() => popupItems.value.length > 0);
const activeId = computed(() => (slashOpen.value ? `${listId}-${active.value}` : undefined));

async function loadCommands() {
  const source = props.slashSource;
  if (!source) return;
  const run = ++commandsRun;
  const next = await listSlashCommands(source).catch(() => []);
  if (run === commandsRun) commands.value = next;
}

watch(slashQuery, (query, previous) => {
  if (query !== null && (previous === null || previous === undefined)) void loadCommands();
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
  if (onSlashKey(event)) return;
  if (event.key === 'Tab' && event.shiftKey && !event.isComposing && cycleMode()) {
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

const voiceMode = computed({
  get: () => (voice.active.value ? 'free' : 'hold'),
  set: (value: string | string[] | null | undefined) => {
    if (value === 'free') handsFree();
    else if (value === 'hold') holdMode();
  },
});

function holdMode() {
  if (voice.active.value) voice.end();
  typing.value = false;
}

function handsFree() {
  typing.value = false;
  voice.start();
}
</script>

<template>
  <form class="composer" data-testid="chat-composer" :data-phone="phone || undefined" @submit.prevent="sendDraft">
    <VSelectButton
      v-if="showVoice && voice.active.value"
      v-model="voiceMode"
      class="modes"
      :options="[
        { value: 'hold', label: t('chat.holdToTalk'), testId: 'chat-voice-hold' },
        { value: 'free', label: t('chat.handsFree'), testId: 'chat-voice-start' },
      ]"
      :label="t('chat.voiceMode')"
      data-testid="chat-voice-modes"
    />
    <div v-if="preparingVoice" class="voice" data-testid="chat-voice-preparing" @keydown.esc.stop.prevent="cancelPreparation">
      <p class="voice-text" role="status">{{ preparationStatus }}</p>
      <VProgressBar v-if="activeDownload && !activeDownload.verifying" :value="activeDownload.percent" :label="preparationStatus" />
      <VButton type="button" size="small" severity="secondary" outlined :label="t('common.cancel')" data-testid="chat-voice-cancel-preparation" @click="cancelPreparation" />
    </div>
    <div v-else-if="voice.active.value" class="voice" data-testid="chat-voice" :data-phase="voice.phase.value" role="status">
      <div class="wave" :data-live="listening || undefined" aria-hidden="true">
        <span v-for="(height, bar) in WAVE_BARS" :key="bar" class="bar" :style="{ '--bar': bar, '--h': `${height}px` }" />
      </div>
      <p class="voice-text" data-testid="chat-voice-status">{{ voiceStatus }}</p>
      <div class="voice-actions">
        <VButton class="pill" :label="voice.muted.value ? t('agents.sessionView.chatVoiceUnmute') : t('agents.sessionView.chatVoiceMute')" severity="secondary" rounded data-testid="chat-voice-mute" @click="voice.toggleMute" />
        <VButton class="pill" :label="t('agents.sessionView.chatVoiceEnd')" rounded data-testid="chat-voice-end" @click="voice.end" />
      </div>
    </div>
    <template v-else>
      <p v-if="talkNote" class="talk-note" :data-cancelling="talk.cancelling.value || undefined" data-testid="chat-talk-note" role="status">{{ talkNote }}</p>
      <VButton v-if="shownSuggestion && talkPanel" v-tooltip="t('agents.sessionView.chatSuggestion')" class="suggestion" :label="shownSuggestion" text severity="secondary" size="small" data-testid="chat-suggestion" @click="acceptSuggestion" />
      <div v-if="talkPanel" class="talk-row" data-testid="chat-talk-row">
        <VButton v-tooltip="t('chat.typeMode')" class="aa" :label="t('chat.typeGlyph')" severity="secondary" rounded :aria-label="t('chat.typeMode')" data-testid="chat-type-mode" @click="typing = true" />
        <VButton
          v-tooltip="t('agents.sessionView.chatTalk')"
          class="talk wide"
          rounded
          :label="t('chat.holdToTalk')"
          :data-holding="talk.holding.value || undefined"
          :data-cancelling="talk.cancelling.value || undefined"
          :aria-label="t('agents.sessionView.chatTalk')"
          data-testid="chat-talk"
          @pointerdown="talk.start"
          @pointermove="talk.move"
          @pointerup="talk.release"
          @pointercancel="talk.release"
          @contextmenu.prevent
        >
          <template #icon><Mic :size="20" /></template>
        </VButton>
        <VButton v-if="showVoice" v-tooltip="t('chat.handsFree')" class="aa" severity="secondary" rounded :aria-label="t('chat.handsFree')" data-testid="chat-voice-start" @click="handsFree">
          <template #icon><Radio :size="18" /></template>
        </VButton>
        <VButton v-if="stop" v-tooltip="t('agents.sessionView.chatStop')" class="aa" severity="danger" rounded :aria-label="t('agents.sessionView.chatStop')" data-testid="chat-stop" @click="stop">
          <template #icon><Square :size="14" fill="currentColor" /></template>
        </VButton>
        <VButton class="aa" text severity="secondary" rounded :aria-label="t('chat.quick.more')" aria-haspopup="menu" data-testid="chat-quick-more" @click="quickMenu?.toggle($event)">
          <template #icon><Ellipsis :size="18" /></template>
        </VButton>
        <VMenu ref="quickMenu" :model="quickItems" :label="t('chat.quick.more')" />
      </div>
      <div v-else class="box" @dragover.prevent @drop.prevent="onDrop">
        <ul v-if="slashOpen" :id="listId" ref="slashList" class="slash" role="listbox" :aria-label="t(popupKind === 'mention' ? 'chat.mention.list' : 'chat.slash.list')" :data-testid="popupKind === 'mention' ? 'chat-mention-list' : 'chat-slash-list'">
          <li v-for="(item, index) in popupItems" :id="`${listId}-${index}`" :key="item.key" class="slash-item" role="option" :aria-selected="index === active" :data-name="item.key" :data-testid="popupKind === 'mention' ? 'chat-mention-item' : 'chat-slash-item'" @pointerdown.prevent @click="pickItem(item)">
            <span class="slash-name">{{ item.label }}</span>
            <span v-if="item.description" v-tooltip="item.description" class="slash-description">{{ item.description }}</span>
          </li>
        </ul>
        <div v-if="attachments.pending.value.length" class="quotes" data-testid="chat-pending-attachments">
          <AttachmentChip v-for="entry in attachments.pending.value" :key="entry.id" :label="uploadName(entry.upload)" :src="uploadSrc(entry.upload)" removable @remove="attachments.remove(entry.id)" />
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
          <VTextarea
            ref="input"
            v-model="draft"
            class="input"
            rows="1"
            :placeholder="shownSuggestion ? '' : t(quotes.length ? 'agents.sessionView.chatPlaceholderQuoted' : 'agents.sessionView.chatPlaceholder')"
            :aria-label="t('agents.sessionView.chatPlaceholder')"
            role="combobox"
            aria-autocomplete="list"
            :aria-expanded="slashOpen"
            :aria-controls="slashOpen ? listId : undefined"
            :aria-activedescendant="activeId"
            data-testid="chat-input"
            @keydown="onKey"
            @paste="onPaste"
          />
          <div v-if="shownSuggestion" class="ghost" data-testid="chat-suggestion">
            <span class="ghost-text">{{ shownSuggestion }}</span>
            <VButton v-tooltip="t('agents.sessionView.chatSuggestion')" class="keycap" :label="t('chat.tabKey')" text severity="secondary" size="small" tabindex="-1" @click="acceptSuggestion" />
          </div>
        </div>
        <div class="foot">
          <template v-if="caps">
            <VButton class="attach" text severity="secondary" size="small" :aria-label="t('chat.attach.button')" data-testid="chat-attach" @click="pickFiles">
              <template #icon><Paperclip :size="14" /></template>
            </VButton>
          </template>
          <OptionPicker v-if="modelOption" ref="modelPicker" :option="modelOption" kind="model" @pick="(id, value) => emit('option', id, value)" />
          <span v-else-if="modelChip" v-tooltip="modelChip" class="model" data-testid="chat-model">{{ modelChip }}</span>
          <OptionPicker v-if="effortOption" ref="effortPicker" :option="effortOption" kind="effort" @pick="(id, value) => emit('option', id, value)" />
          <OptionPicker v-if="modeOption" ref="modePicker" :option="modeOption" kind="mode" @pick="(id, value) => emit('option', id, value)" />
          <McpPicker v-if="mcp.length" ref="mcpPicker" :servers="mcp" :manage="caps?.mcp === 'toggle'" :refresh="refreshMcp" :control="controlMcp" />
          <ExtensionsPanel v-if="acpAgentId" ref="extensionsPanel" :agent-id="acpAgentId" />
          <AgentConfigPanel v-if="acpAgentId" ref="agentConfigPanel" :agent-id="acpAgentId" />
          <ResumePicker ref="resumePicker" :worktree-id="worktreeId" />
          <div class="tail">
            <ContextMeter v-if="context" :fill="context" />
            <span class="room">
              <span v-if="!phone" class="keys" data-testid="chat-keys">{{ t(stop && !caps?.steer ? 'chat.keysQueue' : 'chat.keysHint') }}</span>
            </span>
            <VButton v-if="talkBlocked" v-tooltip="t(secure ? 'chat.talkUnavailable' : 'chat.talkNeedsHttps')" class="talk blocked" text severity="secondary" rounded size="small" aria-disabled="true" :aria-label="t('chat.talkMode')" data-testid="chat-talk-blocked" @click="explainBlocked">
              <template #icon><Mic :size="14" /></template>
            </VButton>
            <VButton v-else-if="talkNeedsSetup" v-tooltip="t('voice.settings.setup.chatHint')" class="talk blocked" text severity="secondary" rounded size="small" :aria-label="t('voice.settings.setup.chatHint')" data-testid="chat-talk-setup" @click="openSettings('voice')">
              <template #icon><Mic :size="14" /></template>
            </VButton>
            <VButton v-else-if="showTalk && phone" v-tooltip="t('chat.talkMode')" class="talk" text severity="secondary" rounded size="small" :aria-label="t('chat.talkMode')" data-testid="chat-talk-mode" @click="typing = false">
              <template #icon><Mic :size="14" /></template>
            </VButton>
            <VButton
              v-else-if="showTalk"
              v-tooltip="t('agents.sessionView.chatTalk')"
              class="talk"
              text
              severity="secondary"
              rounded
              size="small"
              :data-holding="talk.holding.value || undefined"
              :data-cancelling="talk.cancelling.value || undefined"
              :aria-label="t('agents.sessionView.chatTalk')"
              data-testid="chat-talk"
              @pointerdown="talk.start"
              @pointermove="talk.move"
              @pointerup="talk.release"
              @pointercancel="talk.release"
              @contextmenu.prevent
            >
              <template #icon><Mic :size="14" /></template>
            </VButton>
            <VButton v-if="stop && !canSend" v-tooltip="t('agents.sessionView.chatStop')" class="send foot-stop" severity="danger" size="small" :aria-label="t('agents.sessionView.chatStop')" data-testid="chat-stop" @click="stop">
              <template #icon><Square :size="12" fill="currentColor" /></template>
            </VButton>
            <VButton v-else class="send" type="submit" size="small" :disabled="!canSend || sending" :aria-busy="sending" :aria-label="t('agents.sessionView.chatSend')" data-testid="chat-send">
              <template #icon><ArrowUp :size="14" /></template>
            </VButton>
          </div>
        </div>
      </div>
    </template>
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
  position: relative;
  display: flex;
  flex-direction: column;
  --vr-composer-foreground: var(--vr-theme-chat-text, var(--vr-color-text));
  background: var(--vr-theme-composer, var(--vr-color-surface));
  border: 1px solid var(--vr-theme-border, var(--vr-color-border-strong));
  border-radius: var(--vr-radius-2xl);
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
  max-height: 40vh;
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

@container chat-foot (max-width: 720px) {
  .foot :deep(.context-meter .tokens) {
    display: none;
  }
}

.foot {
  container: chat-foot / inline-size;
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
  display: flex;
  flex: 1 1 0;
  flex-wrap: wrap;
  justify-content: flex-end;
  width: 0;
  min-width: 0;
  height: 1lh;
  overflow: hidden;
  font-size: var(--vr-font-size-xs);
}

.room::before {
  content: '';
  height: 100%;
}

.keys {
  flex: none;
  color: var(--vr-color-text-subtle);
  white-space: nowrap;
}

.attach {
  flex: none;
  width: 28px;
  height: 26px;
  padding: 0;
  border-radius: var(--vr-radius-control);
}

.talk {
  flex: none;
  width: 30px;
  height: 30px;
}

.send {
  flex: none;
}

.talk {
  touch-action: none;
  user-select: none;
  -webkit-user-select: none;
}

.talk.blocked {
  opacity: 0.5;
}

.talk[data-holding] {
  transform: scale(1.1);
}

.talk[data-cancelling] {
  color: var(--vr-color-danger);
}

.talk-row {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
}

.aa {
  flex: none;
  width: 44px;
  height: 44px;
}

.foot .foot-stop {
  margin-left: var(--vr-space-1);
}

.talk.wide {
  flex: 1;
  width: auto;
  height: 44px;
}

.talk.wide[data-holding] {
  box-shadow: 0 0 0 4px var(--vr-color-nav-active);
}

.talk.wide[data-cancelling] {
  color: var(--vr-color-accent-contrast);
  background: var(--vr-color-danger);
}

.modes {
  align-self: center;
}

.voice {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: var(--vr-space-3);
}

.wave {
  display: flex;
  align-items: center;
  gap: 5px;
  height: 44px;
}

.bar {
  width: 4px;
  height: var(--h);
  background: var(--vr-color-text);
  border-radius: 2px;
  opacity: 0.5;
}

.wave[data-live] .bar {
  opacity: 1;
  animation: wave calc(var(--vr-motion-slow) * 3) ease-in-out infinite alternate;
  animation-delay: calc(var(--bar) * var(--vr-motion-fast) * -0.7);
}

@keyframes wave {
  from {
    height: 6px;
  }

  to {
    height: var(--h);
  }
}

.voice-text {
  max-width: 300px;
  margin: 0;
  font-size: var(--vr-font-size-label);
  color: var(--vr-color-text-muted);
  text-align: center;
}

.voice-actions {
  display: flex;
  gap: var(--vr-space-3);
}

.pill {
  min-height: 44px;
  padding-inline: var(--vr-space-4);
}

.suggestion {
  justify-content: flex-start;
  max-width: 100%;
  border: 1px dashed var(--vr-color-border);
  border-radius: var(--vr-radius-md);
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
