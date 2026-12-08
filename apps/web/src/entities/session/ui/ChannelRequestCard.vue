<script setup lang="ts">
import { computed, shallowRef } from 'vue';
import { VButton, VMessage, VTextarea, vTooltip } from '../../../shared/ui/kit';
import CardQuestions from './CardQuestions.vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { describeError } from '../model/berth';
import { answerInChannel, requestOptionLabels, settleOpenQuestion, type ChannelMessage, type ChannelRequest, type ChannelSettlement } from '../model/channels';
import { useMay } from '../model/hub';

const props = defineProps<{ channel: string; message: ChannelMessage; request: ChannelRequest; settled: ChannelSettlement | null; own: boolean; clamp?: boolean; readonly?: boolean }>();
const emit = defineEmits<{ answered: [messages: ChannelMessage[]] }>();

const posting = useMay('channels.post');
const busy = shallowRef(false);
const sent = shallowRef(false);
const error = shallowRef<string | null>(null);
const freeText = shallowRef('');
const detailOpen = shallowRef(false);
const blocked = computed(() => busy.value || !posting.value.ok);
const text = computed(() => (props.request.kind === 'permission' ? t('feedback.permission', { tool: props.request.title }) : props.request.title));

const labels = computed(() => requestOptionLabels(props.request));
const freePlaceholder = computed(() => (props.request.card ? t('attention.channel.request.replyOwnWords') : t('attention.channel.request.answerPlaceholder')));

const settledText = computed(() => {
  const settlement = props.settled;
  if (!settlement) return '';
  if (!settlement.answer) return t('attention.channel.request.closed');
  if (settlement.answer === 'local') return t('attention.channel.request.answeredLocally');
  const answer = settlement.answer === 'allow' ? t('feedback.allow') : settlement.answer === 'deny' ? t('feedback.deny') : (labels.value[Number(settlement.answer) - 1] ?? settlement.answer);
  return t('attention.channel.request.answeredBy', { who: settlement.by ?? '', answer });
});

async function answer(token: string) {
  if (busy.value) return;
  busy.value = true;
  try {
    const messages = await answerInChannel(props.channel, props.message.seq, token);
    sent.value = true;
    settleOpenQuestion(props.channel, props.message.seq);
    error.value = null;
    emit('answered', messages);
  } catch (failure) {
    error.value = describeError(failure);
  } finally {
    busy.value = false;
  }
}

function answerFreeText() {
  const value = freeText.value.trim();
  if (value) void answer(value);
}

function onFreeTextKeydown(event: KeyboardEvent) {
  if (event.key !== 'Enter' || event.shiftKey || event.isComposing) return;
  event.preventDefault();
  answerFreeText();
}
</script>

<template>
  <div class="request" data-testid="channel-request" :data-settled="settled ? 'true' : 'false'" :data-kind="request.kind" :data-clamp="clamp ? 'true' : 'false'">
    <p v-tooltip="clamp ? text : undefined" class="content" data-testid="channel-request-content">{{ text }}</p>
    <template v-if="request.detail">
      <pre class="detail" :data-open="!clamp || detailOpen ? 'true' : 'false'" data-testid="channel-request-detail">{{ request.detail }}</pre>
      <VButton v-if="clamp" size="small" text severity="secondary" :label="detailOpen ? t('attention.channel.request.detailCollapse') : t('attention.channel.request.detailExpand')" :aria-expanded="detailOpen" data-testid="channel-request-detail-toggle" @click="detailOpen = !detailOpen" />
    </template>
    <p v-if="settled" class="request-state" data-testid="channel-request-settled">{{ settledText }}</p>
    <p v-else-if="!own && !readonly" class="request-state" data-testid="channel-request-owner-only">{{ t('attention.channel.request.ownerOnly') }}</p>
    <p v-else-if="sent" class="request-state" data-testid="channel-request-sent">{{ t('attention.channel.request.sent') }}</p>
    <div v-else-if="!readonly" class="actions">
      <CardQuestions v-if="request.form" :form="request.form" :disabled="blocked" @send="answer" />
      <template v-else-if="request.kind === 'permission' && !request.options.length">
        <VButton size="small" :disabled="blocked" :label="t('feedback.allow')" data-testid="channel-request-allow" @click="answer('allow')" />
        <VButton size="small" severity="secondary" :disabled="blocked" :label="t('feedback.deny')" data-testid="channel-request-deny" @click="answer('deny')" />
      </template>
      <VButton v-for="(option, index) in labels" v-else :key="index" size="small" :severity="index === 0 ? undefined : 'secondary'" :disabled="blocked" :label="option" data-testid="channel-request-option" @click="answer(String(index + 1))" />
      <form v-if="(request.posted && !request.options.length) || request.card" class="free" @submit.prevent="answerFreeText">
        <VTextarea v-model="freeText" class="free-input" rows="1" auto-resize :placeholder="freePlaceholder" :aria-label="freePlaceholder" :disabled="blocked" data-testid="channel-request-text" @keydown="onFreeTextKeydown" />
        <VButton type="submit" size="small" :disabled="blocked || !freeText.trim()" :label="t('attention.channel.request.answerSend')" data-testid="channel-request-text-send" />
      </form>
    </div>
    <VMessage v-if="error" severity="error" size="small" data-testid="channel-request-error">{{ error }}</VMessage>
  </div>
</template>

<style scoped>
.request {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-1);
  align-items: flex-start;
  padding: var(--vr-space-2);
  margin-top: 2px;
  background: var(--vr-tint-feedback);
  border-radius: var(--vr-radius-md);
}

.request[data-settled='true'] {
  background: var(--vr-color-surface-muted);
}

.content {
  margin: 0;
  font-size: var(--vr-font-size-label);
  overflow-wrap: anywhere;
  white-space: pre-wrap;
}

.request[data-kind='permission'] .content {
  font-weight: 600;
}

.request[data-clamp='true'] .content {
  display: -webkit-box;
  overflow: hidden;
  -webkit-line-clamp: 3;
  -webkit-box-orient: vertical;
}

.detail {
  box-sizing: border-box;
  width: 100%;
  padding: var(--vr-space-1) var(--vr-space-2);
  margin: 0;
  overflow: hidden;
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-xs);
  overflow-wrap: anywhere;
  white-space: pre-wrap;
  background: var(--vr-color-surface-muted);
  border-radius: var(--vr-radius-sm);
}

.detail[data-open='false'] {
  display: -webkit-box;
  -webkit-line-clamp: 3;
  -webkit-box-orient: vertical;
}

.request-state {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--vr-space-2);
}

.free {
  display: flex;
  flex: 1 1 100%;
  gap: var(--vr-space-2);
  align-items: flex-end;
  min-width: 0;
}

.free-input {
  flex: 1;
  min-width: 0;
  font-size: var(--vr-font-size-label);
}
</style>
