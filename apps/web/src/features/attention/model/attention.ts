import { shallowRef, watch } from 'vue';
import { agentName, attentionEdge, channelPanelId, openChannel, openQuestionChannel, openQuestionsLoaded, useBerth, useOpenQuestions, useSessionDock, useSessionStates, type AttentionKind, type OpenQuestion, type SessionState } from '../../../entities/session';
import { hostWindow, isDesktop, listen, openUrl } from '../../../bridge';
import { reviveIssue } from '../../../entities/jira-issue';
import { reviveReview } from '../../../entities/merge-request';
import { useSettings } from '../../../shared/config/settings/store';
import { t } from '../../../shared/lib/i18n/i18n';
import { useDock } from '../../../shared/model/dock';

const RAISED_KINDS = ['reviewRequested', 'reviewQueued', 'ownMrDiscussion', 'ownMrChangesRequested', 'channelUnread', 'taskAssigned', 'taskStatus', 'taskMention'] as const;
type RaisedKind = (typeof RAISED_KINDS)[number];
type NoticeKind = AttentionKind | 'question' | RaisedKind;
export type AttentionToast = { id: number; key: string; kind: NoticeKind; text: string; open: () => void };
type Notice = { key: string; panel: string; agent: string | null; kind: NoticeKind; text: string; url?: string; open: () => void };
type AttentionEvent = { key: string; agent: string | null; kind: NoticeKind; text: string; url?: string };
type Raised = { key: string; source: string; kinds: string[]; label: string; title: string; url: string; detail: string; count: number };

const RAISED_EVENT = 'notice://raised';

const TOAST_MS = 8000;
const TOAST_LIMIT = 4;
const SETTING = {
  needs_feedback: 'notifications.needsFeedback',
  unseen: 'notifications.finished',
  crashed: 'notifications.crashed',
  limit: 'notifications.limit',
  question: 'notifications.channelQuestion',
  reviewRequested: 'notifications.reviewRequested',
  reviewQueued: 'notifications.reviewQueued',
  ownMrDiscussion: 'notifications.ownMrDiscussion',
  ownMrChangesRequested: 'notifications.ownMrChangesRequested',
  channelUnread: 'notifications.channelUnread',
  taskAssigned: 'notifications.taskAssigned',
  taskStatus: 'notifications.taskStatus',
  taskMention: 'notifications.taskMention',
} as const satisfies Record<NoticeKind, string>;

const isRaisedKind = (kind: string): kind is RaisedKind => (RAISED_KINDS as readonly string[]).includes(kind);

const CHANNEL_OBJECT = 'channel:';
const raisedChannel = (raised: Raised): string | null => (raised.source === 'channel' && raised.key.startsWith(CHANNEL_OBJECT) ? raised.key.slice(CHANNEL_OBJECT.length) : null);

export const attentionToasts = shallowRef<readonly AttentionToast[]>([]);
const listeners = new Set<(event: AttentionEvent) => void>();

export function onAttention(listen: (event: AttentionEvent) => void): () => void {
  listeners.add(listen);
  return () => listeners.delete(listen);
}
let counter = 0;

export function dismissAttention(id: number): void {
  attentionToasts.value = attentionToasts.value.filter((toast) => toast.id !== id);
}

export function openAttention(toast: Pick<AttentionToast, 'id' | 'open'>): void {
  dismissAttention(toast.id);
  toast.open();
  void hostWindow.raise().catch(() => undefined);
}

function notifyOs(toast: AttentionToast): void {
  if (typeof Notification === 'undefined') return;
  const show = () => {
    const note = new Notification('Berth', { body: toast.text, tag: `berth-${toast.key}-${toast.kind}` });
    note.onclick = () => {
      note.close();
      openAttention(toast);
    };
  };
  if (Notification.permission === 'granted') show();
  else if (Notification.permission === 'default') void Notification.requestPermission().then((result) => result === 'granted' && show());
}

function deliver(notice: Notice): void {
  if (!useSettings().values.value[SETTING[notice.kind]]) return;
  const focused = document.hasFocus();
  if (focused && useDock().activeKey.value === notice.panel) return;
  const toast: AttentionToast = { id: ++counter, key: notice.key, kind: notice.kind, text: notice.text, open: notice.open };
  if (!focused) {
    for (const listen of listeners) listen({ key: notice.key, agent: notice.agent, kind: notice.kind, text: notice.text, url: notice.url });
    notifyOs(toast);
    return;
  }
  attentionToasts.value = [...attentionToasts.value.filter((entry) => entry.key !== notice.key), toast].slice(-TOAST_LIMIT);
  setTimeout(() => dismissAttention(toast.id), TOAST_MS);
}

function watchAgents(): () => void {
  const berth = useBerth();
  const states = useSessionStates();
  const seen = new Map<string, SessionState['phase']['name']>();
  return watch(
    () => states.value,
    (current) => {
      for (const state of current.values()) {
        const previous = seen.get(state.key);
        seen.set(state.key, state.phase.name);
        if (previous === undefined) continue;
        const kind = attentionEdge(previous, state);
        if (!kind) continue;
        const node = berth?.sessions.value.get(state.key);
        const agent = node && 'Agent' in node.ref ? node.ref.Agent : null;
        if (agent && berth?.entities.value.agents.get(agent)?.work_item) continue;
        deliver({ key: state.key, panel: state.key, agent, kind, text: t(`attention.${kind}`, { name: state.name }), open: () => useSessionDock().openKey(state.key) });
      }
    },
    { immediate: true, flush: 'sync' },
  );
}

const questionKey = (question: OpenQuestion) => `question:${question.channel}:${question.message.seq}`;

function watchQuestions(): () => void {
  const questions = useOpenQuestions();
  let notified: Set<string> | null = null;
  return watch(
    questions,
    (current) => {
      if (!openQuestionsLoaded()) return;
      if (!notified) {
        notified = new Set(current.map(questionKey));
        return;
      }
      for (const question of current) {
        const key = questionKey(question);
        if (notified.has(key)) continue;
        notified.add(key);
        const author = question.message.authorAgent;
        const name = author ? agentName(author) : question.message.authorName;
        const text = t(question.request.kind === 'approval' ? 'attention.approval' : 'attention.question', { name, title: question.request.title });
        deliver({ key, panel: channelPanelId(question.channel), agent: author, kind: 'question', text, open: () => openQuestionChannel(question) });
      }
    },
    { immediate: true },
  );
}

function raisedText(raised: Raised, kinds: RaisedKind[]): string {
  const params = { label: raised.label, title: raised.title, count: raised.count, status: raised.detail };
  const [only] = kinds;
  return kinds.length === 1 && only ? t(`attention.notice.${only}`, params) : t('attention.notice.several', params);
}

function openRaised(raised: Raised): void {
  const channel = raisedChannel(raised);
  if (channel) return openChannel(channel);
  const panel = raised.source === 'task' ? reviveIssue(raised.key) : reviveReview(raised.key);
  if (panel) useDock().openPanel(panel);
  else if (raised.url) void openUrl(raised.url);
}

function watchRaised(): () => void {
  let stopped = false;
  let unlisten: (() => void) | null = null;
  void listen<Raised>(RAISED_EVENT, ({ payload: raised }) => {
    const assigned = raised.kinds.includes('taskAssigned');
    const kinds = raised.kinds.filter(isRaisedKind).filter((kind) => !(assigned && kind === 'taskStatus'));
    const [kind] = kinds;
    if (!kind) return;
    const channel = raisedChannel(raised);
    deliver({ key: raised.key, panel: channel ? channelPanelId(channel) : raised.key, agent: null, kind, text: raisedText(raised, kinds), url: raised.url || undefined, open: () => openRaised(raised) });
  }).then((stop) => {
    if (stopped) stop();
    else unlisten = stop;
  });
  return () => {
    stopped = true;
    unlisten?.();
  };
}

export function initAttention(): () => void {
  if (!useBerth() || !isDesktop) return () => undefined;
  const stops = [watchAgents(), watchQuestions(), watchRaised()];
  return () => {
    for (const stop of stops) stop();
  };
}
