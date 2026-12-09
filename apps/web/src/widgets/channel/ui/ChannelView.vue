<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, shallowRef, useTemplateRef, watch } from 'vue';
import type { DockviewPanelApi } from 'dockview-vue';
import { VButton, VMessage, VTag, VTextarea, vTooltip } from '../../../shared/ui/kit';
import { Bot, Layers, UserRound } from '../../../shared/ui/icons';
import { openUrl } from '../../../bridge';
import JumpToLatest from '../../../shared/ui/jump-to-latest/JumpToLatest.vue';
import { useJumpToLatest } from '../../../shared/ui/jump-to-latest/useJumpToLatest';
import { t, useI18n } from '../../../shared/lib/i18n/i18n';
import { agentName, ChannelRequestCard, channelRequestOf, describeError, grantChannelAccess, isAgentMessage, isChannelReply, isNoteMessage, isOwnAgentRequest, onChannelAppended, ownAgentsFor, postKindOf, postNote, postToChannel, joinChannel, listOtherMachines, placedChannels, promoteChannelMessage, readChannel, readLocalChannel, readChannelGrants, readPresence, refreshChannels, revokeChannelGrant, settlementOf, useMay, useOpenQuestions, type ChannelGrant, type ChannelMessage, type ChannelPresent, type Machine } from '../../../entities/session';

const POLL_MS = 4000;
const PIN_PX = 48;
const POST_KIND_LABEL = { summary: 'attention.channel.postKind.summary', result: 'attention.channel.postKind.result', question: 'attention.channel.postKind.question', approval: 'attention.channel.postKind.approval' } as const;

const props = defineProps<{ channel: string; join?: boolean; local?: boolean; panel?: DockviewPanelApi }>();

const { formatDate } = useI18n();
const messages = shallowRef<ChannelMessage[]>([]);
const draft = shallowRef('');
const error = shallowRef<string | null>(null);
const present = shallowRef<ChannelPresent[]>([]);
const busy = shallowRef(false);
const posting = useMay('channels.post');
const noting = useMay('context.write');
const openQuestions = useOpenQuestions();
const waitsHere = (seq: number) => props.local === true && openQuestions.value.some((question) => question.personal && question.channel === props.channel && question.message.seq === seq);
const rows = computed(() =>
  messages.value
    .filter((message) => !isChannelReply(message))
    .map((message) => {
      const request = channelRequestOf(message);
      const answerable = request ? waitsHere(message.seq) : false;
      return { message, request, kind: postKindOf(message), settled: request ? settlementOf(messages.value, message) : null, own: request ? answerable || isOwnAgentRequest(message) : false, readonly: props.local === true && !answerable };
    }),
);

function answered(incoming: ChannelMessage[]) {
  void append(incoming);
  void refreshChannels();
}

const grants = shallowRef<ChannelGrant[]>([]);
const granting = shallowRef<number | null>(null);
const ownAgents = computed(() => ownAgentsFor(props.channel, messages.value));
const promoted = shallowRef<ReadonlySet<number>>(new Set());
const list = useTemplateRef<HTMLElement>('list');
const latest = useJumpToLatest(list, PIN_PX);
let atEnd = true;
const trackEnd = () => {
  const el = list.value;
  if (el?.clientHeight) atEnd = el.scrollHeight - el.scrollTop - el.clientHeight < PIN_PX;
};
const keepEnd = new ResizeObserver(() => {
  if (atEnd && list.value) list.value.scrollTop = list.value.scrollHeight;
});
watch(
  list,
  (el, old) => {
    old?.removeEventListener('scroll', trackEnd);
    keepEnd.disconnect();
    if (!el) return;
    el.addEventListener('scroll', trackEnd, { passive: true });
    keepEnd.observe(el);
  },
  { immediate: true, flush: 'post' },
);
let timer: ReturnType<typeof setTimeout> | undefined;
let stopped = false;

async function append(incoming: ChannelMessage[]) {
  const known = new Set(messages.value.map((message) => message.seq));
  const fresh = incoming.filter((message) => !known.has(message.seq));
  if (!fresh.length) return;
  const el = list.value;
  const pinned = !el || el.scrollHeight - el.scrollTop - el.clientHeight < PIN_PX;
  messages.value = [...messages.value, ...fresh].sort((a, b) => a.seq - b.seq);
  if (pinned) {
    await nextTick();
    if (list.value) list.value.scrollTop = list.value.scrollHeight;
  } else latest.markUnseen();
}

let readCursor = 0;

const hidden = () => (props.panel !== undefined && !props.panel.isVisible) || document.visibilityState !== 'visible';

async function readNew() {
  if (hidden()) return;
  const incoming = props.local ? await readLocalChannel(props.channel, readCursor) : await readChannel(props.channel, readCursor);
  readCursor = Math.max(readCursor, ...incoming.map((message) => message.seq));
  await append(incoming);
  error.value = null;
}

async function poll() {
  if (props.local) {
    await readNew().catch((failure) => (error.value = describeError(failure)));
    return;
  }
  try {
    await readNew();
    void refreshChannels();
    present.value = await readPresence(props.channel).catch(() => []);
    grants.value = await readChannelGrants(props.channel).catch(() => []);
  } catch (failure) {
    error.value = describeError(failure);
  }
  if (!stopped) timer = setTimeout(() => void poll(), POLL_MS);
}

const stopPush = onChannelAppended((channel) => {
  if (channel === props.channel && !props.local) void readNew().catch((failure) => (error.value = describeError(failure)));
});

const activeNote = computed(() => {
  const last = messages.value.filter(isNoteMessage).at(-1);
  return last?.content ? last : null;
});

async function run(action: () => Promise<ChannelMessage[]>, clearDraft: boolean) {
  if (busy.value) return;
  busy.value = true;
  try {
    await append(await action());
    if (clearDraft) draft.value = '';
    error.value = null;
  } catch (failure) {
    error.value = describeError(failure);
  } finally {
    busy.value = false;
  }
}

function send() {
  const content = draft.value.trim();
  if (content && posting.value.ok && !props.local) void run(() => postToChannel(props.channel, content), true);
}

function sendNote() {
  const content = draft.value.trim();
  if (content && noting.value.ok && !props.local) void run(() => postNote(props.channel, content), true);
}

function clearNote() {
  void run(() => postNote(props.channel, ''), false);
}

async function promote(message: ChannelMessage) {
  try {
    await promoteChannelMessage(props.channel, message.seq);
    promoted.value = new Set(promoted.value).add(message.seq);
    error.value = null;
  } catch (failure) {
    error.value = describeError(failure);
  }
}

function grantChoices(message: ChannelMessage) {
  return ownAgents.value.filter((agent) => !grants.value.some((grant) => grant.agent === agent.id && grant.member === message.author));
}

function toggleGrant(message: ChannelMessage) {
  granting.value = granting.value === message.seq ? null : message.seq;
}

async function grantTo(message: ChannelMessage, agent: string) {
  try {
    grants.value = await grantChannelAccess(props.channel, agent, message.author);
    granting.value = null;
    error.value = null;
  } catch (failure) {
    error.value = describeError(failure);
  }
}

async function revoke(grant: ChannelGrant) {
  try {
    grants.value = await revokeChannelGrant(grant);
    error.value = null;
  } catch (failure) {
    error.value = describeError(failure);
  }
}

function onKeydown(event: KeyboardEvent) {
  if (event.key !== 'Enter' || event.shiftKey || event.isComposing) return;
  event.preventDefault();
  send();
}

function catchUp() {
  if (!stopped) void readNew().catch((failure) => (error.value = describeError(failure)));
}

const shownChange = props.panel?.onDidVisibilityChange((event) => {
  if (event.isVisible) catchUp();
});
document.addEventListener('visibilitychange', catchUp);
if (props.local) window.addEventListener('focus', catchUp);

const placement = computed(() => placedChannels.value[props.channel] ?? null);
const placedMachine = shallowRef<Machine | null>(null);
const placedSandbox = computed(() => placement.value?.isolation === 'sandbox');
const sandboxGone = shallowRef(false);

watch(
  () => placement.value?.machine,
  (placedOn) => {
    placedMachine.value = null;
    sandboxGone.value = false;
    if (placedOn) void listOtherMachines()
      .then((machines) => {
        if (placement.value?.machine !== placedOn) return;
        const found = machines.find((machine) => machine.name === placedOn) ?? null;
        if (placedSandbox.value) sandboxGone.value = !found;
        else placedMachine.value = found;
      })
      .catch(() => undefined);
  },
  { immediate: true },
);

onMounted(async () => {
  if (props.join) await joinChannel(props.channel);
  if (!stopped) void poll();
});
onBeforeUnmount(() => {
  stopped = true;
  clearTimeout(timer);
  keepEnd.disconnect();
  list.value?.removeEventListener('scroll', trackEnd);
  stopPush();
  shownChange?.dispose();
  document.removeEventListener('visibilitychange', catchUp);
  window.removeEventListener('focus', catchUp);
});
</script>

<template>
  <section class="channel" data-testid="channel-view">
    <header class="head">
      {{ t('attention.channel.messages', { key: channel }) }}
      <VTag v-if="local" :value="t('attention.channels.local.tag')" severity="secondary" data-testid="channel-local-tag" />
    </header>
    <div v-if="placement" class="placed" data-testid="channel-placed">
      <Layers :size="14" aria-hidden="true" />
      <span v-if="placedSandbox" class="placed-text">{{ t('attention.channel.placedSandbox', { machine: placement.machine }) }}</span>
      <span v-else class="placed-text">{{ t('attention.channel.placedOn', { machine: placement.machine, isolation: placement.isolation === 'container' ? t('agents.newSession.where.container') : t('agents.newSession.where.host') }) }}</span>
      <VButton v-if="placedMachine?.webUrl" link size="small" :label="t('attention.channel.placedOpen', { machine: placement.machine })" data-testid="channel-placed-open" @click="openUrl(placedMachine.webUrl)" />
    </div>
    <VMessage v-if="placedMachine && !placedMachine.live" class="banner" severity="warn" size="small" data-testid="channel-placed-offline">{{ t('attention.channel.placedOffline', { machine: placedMachine.name }) }}</VMessage>
    <VMessage v-else-if="placedMachine && !placedMachine.webUrl" class="banner" severity="info" size="small" data-testid="channel-placed-no-route">{{ t('attention.channel.placedNoRoute', { machine: placedMachine.name }) }}</VMessage>
    <VMessage v-if="sandboxGone" class="banner" severity="warn" size="small" data-testid="channel-sandbox-gone">{{ t('attention.channel.sandboxGone') }}</VMessage>
    <VMessage v-if="placedSandbox" class="banner" severity="secondary" size="small" data-testid="channel-sandbox-no-terminal">{{ t('attention.channel.sandboxNoTerminal') }}</VMessage>
    <VMessage v-if="local" class="banner" severity="secondary" size="small" data-testid="channel-local-banner">{{ t('attention.channels.local.banner') }}</VMessage>
    <p v-if="present.length" class="presence" data-testid="channel-presence">{{ t('attention.channel.present', { who: present.map((p) => (p.agents.length ? `${p.name} (${p.agents.join(', ')})` : p.name)).join('; ') }) }}</p>
    <p v-if="activeNote" class="note" data-testid="channel-note">
      <span class="note-text">{{ t('attention.channel.noteBy', { name: activeNote.authorName, text: activeNote.content }) }}</span>
      <VButton v-if="!local" class="note-clear" text severity="secondary" size="small" :disabled="busy || !noting.ok" :label="t('attention.channel.noteClear')" data-testid="channel-note-clear" @click="clearNote" />
    </p>
    <p v-if="grants.length" class="grants" data-testid="channel-grants">
      <span>{{ t('attention.channel.grants') }}</span>
      <span v-for="grant in grants" :key="`${grant.agent}:${grant.member}`" class="grant" data-testid="channel-grant">
        {{ t('attention.channel.grant', { member: grant.member_name, agent: agentName(grant.agent) }) }}
        <VButton link size="small" :label="t('attention.channel.revoke')" :aria-label="t('attention.channel.revokeLabel', { member: grant.member_name, agent: agentName(grant.agent) })" data-testid="channel-grant-revoke" @click="revoke(grant)" />
      </span>
    </p>
    <div class="list-box">
      <ol ref="list" class="messages" data-testid="channel-messages">
        <li v-if="!rows.length" class="empty" data-testid="channel-empty">{{ t('attention.channel.empty') }}</li>
        <li v-for="row in rows" :key="row.message.seq" class="message" :data-author-kind="row.message.authorKind" data-testid="channel-message">
          <span v-tooltip="isAgentMessage(row.message) ? t('attention.channel.agent') : t('attention.channel.person')" class="marker" :aria-label="isAgentMessage(row.message) ? t('attention.channel.agent') : t('attention.channel.person')">
            <Bot v-if="isAgentMessage(row.message)" :size="14" />
            <UserRound v-else :size="14" />
          </span>
          <div class="body">
            <div class="meta">
              <span class="author" data-testid="channel-author">{{ row.message.authorName }}</span>
              <span class="time">{{ formatDate(row.message.createdAt, { timeStyle: 'short' }) }}</span>
              <VTag v-if="row.kind" :value="t(POST_KIND_LABEL[row.kind])" severity="secondary" data-testid="channel-post-kind" :data-kind="row.kind" />
              <VTag v-if="isNoteMessage(row.message)" :value="t('attention.channel.noteTag')" severity="secondary" data-testid="channel-note-tag" />
              <span v-if="promoted.has(row.message.seq)" class="time" data-testid="channel-promoted">{{ t('attention.channel.promoted') }}</span>
              <VButton v-else-if="row.message.promotable && !local" v-tooltip="t('attention.channel.promoteHint')" link size="small" :label="t('attention.channel.promote')" data-testid="channel-promote" @click="promote(row.message)" />
              <VButton v-if="row.message.grantable && !local && grantChoices(row.message).length" v-tooltip="t('attention.channel.grantOfferHint', { name: row.message.authorName })" link size="small" :label="t('attention.channel.grantOffer', { name: row.message.authorName })" :aria-expanded="granting === row.message.seq" data-testid="channel-grant-open" @click="toggleGrant(row.message)" />
            </div>
            <ChannelRequestCard v-if="row.request" :channel="channel" :message="row.message" :request="row.request" :settled="row.settled" :own="row.own" :readonly="row.readonly" @answered="answered" />
            <p v-else class="content">{{ isNoteMessage(row.message) && !row.message.content ? t('attention.channel.noteCleared') : row.message.content }}</p>
            <div v-if="granting === row.message.seq" class="actions" data-testid="channel-grant-choice">
              <VButton v-for="agent in grantChoices(row.message)" :key="agent.id" size="small" severity="secondary" :label="agent.name" :aria-label="t('attention.channel.grantAgentLabel', { member: row.message.authorName, agent: agent.name })" data-testid="channel-grant-agent" @click="grantTo(row.message, agent.id)" />
            </div>
          </div>
        </li>
      </ol>
      <JumpToLatest v-if="latest.away.value" :unseen="latest.unseen.value" @jump="latest.jump" />
    </div>
    <VMessage v-if="error" class="error" severity="error" size="small" data-testid="channel-error">{{ error }}</VMessage>
    <template v-if="!local">
      <p v-if="!posting.ok" class="denied" role="status" data-testid="channel-post-denied">{{ posting.reason }}</p>
      <p v-if="!noting.ok" class="denied" role="status" data-testid="channel-note-denied">{{ noting.reason }}</p>
      <form class="post" @submit.prevent="send">
        <VTextarea v-model="draft" class="input" rows="2" :placeholder="t('attention.channel.placeholder')" :aria-label="t('attention.channel.placeholder')" :disabled="!posting.ok && !noting.ok" data-testid="channel-input" @keydown="onKeydown" />
        <VButton v-tooltip="noting.ok ? t('attention.channel.noteHint') : noting.reason" severity="secondary" size="small" :disabled="busy || !noting.ok || !draft.trim()" :label="t('attention.channel.note')" data-testid="channel-note-send" @click="sendNote" />
        <VButton type="submit" size="small" :disabled="busy || !posting.ok || !draft.trim()" :label="t('attention.channel.send')" data-testid="channel-send" />
      </form>
    </template>
  </section>
</template>

<style scoped>
.channel {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
  background: var(--vr-color-surface);
}

.placed {
  display: flex;
  gap: var(--vr-space-2);
  align-items: center;
  padding: var(--vr-space-2) var(--vr-space-4);
  font-size: var(--vr-font-size-sm);
  color: var(--vr-color-text-muted);
}

.placed-text {
  flex: 1;
  min-width: 0;
}

.head {
  display: flex;
  gap: var(--vr-space-3);
  align-items: center;
  padding: var(--vr-space-2) var(--vr-space-4);
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
  border-bottom: 1px solid var(--vr-color-border);
}

.banner {
  margin: var(--vr-space-2) var(--vr-space-4);
}

.note {
  display: flex;
  gap: var(--vr-space-2);
  align-items: baseline;
  justify-content: space-between;
  padding: var(--vr-space-2) var(--vr-space-4);
  background: var(--vr-color-surface-muted);
  margin: 0;
  font-size: var(--vr-font-size-xs);
  border-bottom: 1px solid var(--vr-color-border);
}

.note-text {
  min-width: 0;
  overflow-wrap: anywhere;
  white-space: pre-wrap;
}

.presence {
  padding: 6px var(--vr-space-4);
  margin: 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
  border-bottom: 1px solid var(--vr-color-border);
}

.grants {
  display: flex;
  flex-wrap: wrap;
  gap: var(--vr-space-2);
  padding: 6px var(--vr-space-4);
  margin: 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
  border-bottom: 1px solid var(--vr-color-border);
}

.grant {
  color: var(--vr-color-text);
}

.list-box {
  position: relative;
  display: flex;
  flex: 1;
  flex-direction: column;
  min-height: 0;
}

.messages {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: var(--vr-space-4);
  min-height: 0;
  padding: var(--vr-space-4);
  margin: 0;
  overflow-y: auto;
  list-style: none;
}

.empty {
  margin: auto;
  color: var(--vr-color-text-muted);
}

.message {
  display: flex;
  gap: var(--vr-space-2);
}

.marker {
  display: inline-flex;
  flex: none;
  align-items: center;
  justify-content: center;
  width: 24px;
  height: 24px;
  color: var(--vr-color-text-muted);
  background: var(--vr-color-surface-muted);
  border-radius: var(--vr-radius-md);
}

.message[data-author-kind='agent'] .marker {
  color: var(--vr-color-accent-contrast);
  background: var(--vr-color-accent);
}

.body {
  min-width: 0;
}

.meta {
  display: flex;
  gap: var(--vr-space-2);
  align-items: baseline;
  font-size: var(--vr-font-size-xs);
}

.author {
  font-weight: 600;
}

.time {
  color: var(--vr-color-text-muted);
}

.content {
  margin: 2px 0 0;
  font-size: var(--vr-font-size-sm);
  overflow-wrap: anywhere;
  white-space: pre-wrap;
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--vr-space-2);
}

.denied {
  padding: var(--vr-space-1) var(--vr-space-4) 0;
  margin: 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
  overflow-wrap: anywhere;
}

.post {
  display: flex;
  gap: var(--vr-space-2);
  align-items: flex-end;
  padding: var(--vr-space-3);
  border-top: 1px solid var(--vr-color-border);
}

.error {
  margin: 0 var(--vr-space-4);
}

.input {
  flex: 1;
  resize: none;
}
</style>
