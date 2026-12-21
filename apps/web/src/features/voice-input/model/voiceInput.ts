import { computed, shallowRef, watch } from 'vue';
import { createDictation, type HoldToTalkIssue } from '../../../shared/lib/dictation';
import { stripSpeechFillers } from '../../../shared/lib/speechFillers';
import { useDock } from '../../../shared/model/dock';
import { useSettings } from '../../../shared/config/settings/store';
import { tr, type PlainKey } from '../../../shared/lib/i18n/translate';
import { describeError, submitPrompt, useBerth, type SessionNode } from '../../../entities/session';

const NOTICE_MS = 3500;
const ARMED_MS = 10_000;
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

const { values } = useSettings();
const wakeKey = shallowRef<string | null>(null);
const armedAt = shallowRef(0);
const wakeHeard = shallowRef(false);
let noticeTimer: ReturnType<typeof setTimeout> | undefined;
let wakePausedForTest = false;
let captureCount = 0;
let captureOwner: (() => void) | null = null;
let suppressNextSentNotice = false;

export const voiceNotice = shallowRef('');
export const wakePhrase = computed(() => values.value['voice.wakePhrase'].trim());

const sessionOf = (key: string | null): SessionNode | undefined => (key ? useBerth()?.sessions.value.get(key) : undefined);

export function repoDirOf(key: string | null): string | undefined {
  if (!key) return undefined;
  const berth = useBerth();
  if (!berth) return undefined;
  for (const ws of berth.tree.value) {
    for (const proj of ws.projects) {
      for (const wt of proj.worktrees) {
        if (wt.sessions.some((s) => s.key === key) || wt.ended.some((s) => s.key === key) || wt.archived.some((s) => s.key === key)) {
          return wt.path;
        }
      }
    }
  }
  return undefined;
}

export const wakeSession = computed(() => sessionOf(wakeKey.value) ?? null);
export const wakeArmed = computed(() => armedAt.value > 0 || wakeHeard.value);

function notify(text: string) {
  voiceNotice.value = text;
  clearTimeout(noticeTimer);
  noticeTimer = setTimeout(() => (voiceNotice.value = ''), NOTICE_MS);
}

async function deliver(key: string | null, text: string) {
  const skipSent = suppressNextSentNotice;
  suppressNextSentNotice = false;
  const session = sessionOf(key);
  if (!session) return notify(tr('voice.gone'));
  try {
    const ref = session.ref;
    await submitPrompt(ref, text);
    if (!skipSent) notify(tr('voice.sent', { name: session.name, text }));
  } catch (e) {
    notify(describeError(e));
  }
}

function word(text: string): string {
  return text.toLowerCase().replace(/[^\p{L}\p{N}]/gu, '');
}

function afterPhrase(text: string, phrase: string): string | null {
  const wanted = phrase.split(/\s+/).map(word).filter(Boolean);
  const words = text.split(/\s+/).filter(Boolean);
  const keys = words.map(word);
  if (!wanted.length) return null;
  for (let i = 0; i + wanted.length <= keys.length; i++) {
    if (wanted.every((part, j) => keys[i + j] === part))
      return words
        .slice(i + wanted.length)
        .join(' ')
        .replace(/^[^\p{L}\p{N}]+/u, '');
  }
  return null;
}

function listenFor(): string {
  if (armedAt.value && Date.now() - armedAt.value < ARMED_MS) return '';
  armedAt.value = 0;
  return wakePhrase.value;
}

const wake = createDictation({
  onSend: heard,
  wakePhrase: listenFor,
  repoDir: () => repoDirOf(wakeKey.value),
  onCleanupNotice: (reason) => {
    suppressNextSentNotice = true;
    notify(tr('voice.cleanupSkipped', { reason }));
  },
  onIssue: (issue, errorMessage) => {
    if (issue === 'short' || issue === 'empty') return;
    stopWakeWord();
    notify(issue === 'failed' && errorMessage ? errorMessage : tr(ISSUES[issue]));
  },
  onWoke: () => (wakeHeard.value = true),
  onSettled: () => {
    wakeHeard.value = false;
    resumeWake();
  },
});

export const wakeLoading = computed(() => wake.holding.value && !wake.ready.value);
export const voiceTranscript = wake.transcript;

function heard(text: string) {
  if (!wakeKey.value) return;
  const armed = armedAt.value > 0 && Date.now() - armedAt.value < ARMED_MS;
  armedAt.value = 0;
  const rest = armed ? text : afterPhrase(text, wakePhrase.value);
  if (rest === null) return;
  const prompt = stripSpeechFillers(rest).trim();
  if (prompt) return deliver(wakeKey.value, prompt);
  if (!armed) armedAt.value = Date.now();
}

function resumeWake() {
  if (!wakePausedForTest && captureCount === 0 && wakeKey.value && !wake.holding.value) wake.listen();
}

function suspendWakeWord(): () => void {
  captureCount += 1;
  wakeHeard.value = false;
  armedAt.value = 0;
  wake.stopListening();
  return () => {
    captureCount -= 1;
    resumeWake();
  };
}

export function claimVoiceMic(cancel: () => void): () => void {
  const resume = suspendWakeWord();
  captureOwner?.();
  captureOwner = cancel;
  return () => {
    if (captureOwner === cancel) captureOwner = null;
    resume();
  };
}

export function pauseWakeForTest() {
  wakePausedForTest = true;
  wakeHeard.value = false;
  wake.stopListening();
}

export function resumeWakeAfterTest() {
  if (!wakePausedForTest) return;
  wakePausedForTest = false;
  resumeWake();
}

function sessionInView(): string | null {
  const key = useDock().activeKey.value;
  return sessionOf(key) ? key : null;
}

export function stopWakeWord() {
  wakeKey.value = null;
  armedAt.value = 0;
  wakeHeard.value = false;
  wake.stopListening();
}

watch(wakeSession, (session) => {
  if (!wakeKey.value || session) return;
  stopWakeWord();
  notify(tr('voice.gone'));
});

export function toggleWakeWord() {
  if (wakeKey.value) return stopWakeWord();
  if (!wake.supported) return notify(tr('voice.unsupported'));
  const key = sessionInView();
  if (!key) return notify(tr('voice.noSession'));
  wakeKey.value = key;
  resumeWake();
}
