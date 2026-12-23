<script setup lang="ts">
import { computed, shallowRef, useId, useTemplateRef, watch } from 'vue';
import { ChevronDown, ChevronUp, MessageSquare, TriangleAlert } from '../../../shared/ui/icons';
import { VButton, VIconButton, VMessage, VTag, vTooltip } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { allowRequest, alwaysAllowRequest, answerFeedbackForm, chooseOption, denyRequest, feedbackText, isYesNoPermission, offersAlways, type AcpAnswers, type FeedbackRequest, type SessionRef } from '../../../entities/session';
import type { FeedNote } from '../model/feedNotes';
import { useDigitKeys } from '../model/digitKey';
import QuestionForm from './QuestionForm.vue';

type Choice = { label: string; title?: string; primary: boolean; testid: string; run: () => Promise<void>; note: Omit<FeedNote, 'id' | 'afterKey'> };

const props = withDefaults(defineProps<{ session: SessionRef; request: FeedbackRequest; agentLabel: string; place: string; questions?: 'none' | 'choice' | 'typed'; panelId?: string }>(), { questions: 'none' });
const emit = defineEmits<{ resolved: [note: Omit<FeedNote, 'id' | 'afterKey'>] }>();

const code = computed(() => props.request.detail);
const form = computed(() => (props.questions !== 'none' && 'Agent' in props.session ? props.request.form : undefined));
const introduction = computed(() => {
  const title = props.request.title.trim();
  if (!form.value || /^(?:The agent|\S+) has (?:a question|\d+ questions?)\.?$/i.test(title)) return '';
  return form.value.questions.some((question) => question.text.trim() === title) ? '' : title;
});
const requestKey = computed(() => props.request.request_id || `${props.request.kind}:${props.request.title}:${props.request.detail ?? ''}`);
const inFlight = shallowRef<string | null>(null);
const locked = computed(() => inFlight.value === requestKey.value);
const formKey = computed(() => JSON.stringify([props.session, requestKey.value]));
const delivery = shallowRef<{ status: 'sending' | 'sent' | 'failed' }>();
const collapsed = shallowRef(false);
const formId = useId();
const formLocked = computed(() => delivery.value?.status === 'sending' || delivery.value?.status === 'sent');
const pendingCount = computed(() => props.request.pending_count ?? 1);

watch(requestKey, () => {
  inFlight.value = null;
});
watch(formKey, () => {
  delivery.value = undefined;
  collapsed.value = false;
}, { flush: 'sync' });

async function submitForm(answers: AcpAnswers) {
  if (!form.value || !('Agent' in props.session) || formLocked.value) return;
  const { Agent: agent } = props.session;
  const attempt = { status: 'sending' } as const;
  delivery.value = attempt;
  const asked = form.value.questions.flatMap((question) => (answers[question.id] ?? []).map((value) => question.choices.find((choice) => choice.value === value)?.name ?? value));
  try {
    await answerFeedbackForm(agent, answers, props.request.request_id);
  } catch {
    if (delivery.value === attempt) {
      delivery.value = { status: 'failed' };
      collapsed.value = false;
    }
    return;
  }
  if (delivery.value === attempt) delivery.value = { status: 'sent' };
  if (!('Agent' in props.session) || props.session.Agent !== agent) return;
  emit('resolved', { text: t('feedback.answered', { answer: asked.join(', ') }), code: null });
}

const choices = computed<Choice[]>(() => {
  const { request, session } = props;
  if (form.value) return [];
  if (!isYesNoPermission(request)) {
    return request.options.map((option, index) => ({ label: option, primary: index === 0, testid: 'feedback-option', run: () => chooseOption(session, index, request.request_id), note: { text: t('feedback.answered', { answer: option }), code: null } }));
  }
  const list: Choice[] = [{ label: t('feedback.allow'), primary: true, testid: 'feedback-allow', run: () => allowRequest(session), note: { text: t('feedback.allowed'), code: code.value } }];
  if (offersAlways(request)) list.push({ label: t('feedback.always'), title: t('feedback.alwaysTitle'), primary: false, testid: 'feedback-always', run: () => alwaysAllowRequest(session), note: { text: t('feedback.allowed'), code: code.value } });
  list.push({ label: t('feedback.deny'), primary: false, testid: 'feedback-deny', run: () => denyRequest(session), note: { text: t('feedback.denied'), code: code.value } });
  return list;
});

async function pick(choice: Choice) {
  if (locked.value) return;
  const key = requestKey.value;
  inFlight.value = key;
  try {
    await choice.run();
    emit('resolved', choice.note);
  } finally {
    if (inFlight.value === key) inFlight.value = null;
  }
}

const card = useTemplateRef<HTMLElement>('card');

useDigitKeys(card, () => props.panelId, (index) => {
  const choice = choices.value[index];
  if (!choice) return false;
  void pick(choice).catch(() => undefined);
  return true;
});
</script>

<template>
  <section ref="card" class="card" :class="{ 'question-card': form }" data-testid="chat-feedback" :data-kind="request.kind" :data-request-id="request.request_id || undefined" :aria-label="form ? t('feedback.asks', { agent: agentLabel }) : feedbackText(request)">
    <h3 class="title">
      <MessageSquare v-if="form" :size="16" class="icon" aria-hidden="true" />
      <TriangleAlert v-else :size="16" class="icon" />
      <span>{{ form ? t('feedback.asks', { agent: agentLabel }) : feedbackText(request) }}</span>
      <VTag v-if="pendingCount > 1" class="queue-count" :value="`1 / ${pendingCount}`" severity="secondary" data-testid="feedback-queue-count" />
      <VIconButton v-if="form" class="question-toggle" :label="t(collapsed ? 'feedback.expandQuestions' : 'feedback.collapseQuestions')" :aria-expanded="!collapsed" :aria-controls="formId" data-testid="question-toggle" @click="collapsed = !collapsed">
        <template #icon><component :is="collapsed ? ChevronDown : ChevronUp" :size="16" aria-hidden="true" /></template>
      </VIconButton>
    </h3>
    <p v-if="form && place && !collapsed" class="sub">{{ place }}</p>
    <code v-if="!form && code" class="code mono" data-testid="feedback-detail">{{ code }}</code>
    <p v-if="!form && (place || request.kind === 'Question')" class="sub">{{ [place ? t('feedback.place', { place }) : '', request.kind === 'Question' ? t('feedback.asks', { agent: agentLabel }) : ''].filter(Boolean).join(' · ') }}</p>
    <QuestionForm v-if="form" v-show="!collapsed" :key="formKey" :id="formId" :form="form" :typed="questions === 'typed'" :locked="formLocked" :sending="delivery?.status === 'sending'" :sent="delivery?.status === 'sent'" :panel-id="panelId" @submit="submitForm">
      <template #context>
        <p v-if="introduction" class="introduction">{{ introduction }}</p>
        <code v-if="code" class="code mono" data-testid="feedback-detail">{{ code }}</code>
      </template>
      <template #status>
        <VMessage v-if="delivery?.status === 'failed'" severity="error" role="alert" data-testid="question-error">{{ t('chat.question.sendError') }}</VMessage>
      </template>
    </QuestionForm>
    <div v-else class="actions">
      <VButton v-for="(choice, index) in choices" :key="index" v-tooltip="choice.title" class="action" size="small" :severity="choice.primary ? undefined : 'secondary'" :disabled="locked" :data-testid="choice.testid" @click="pick(choice)">
        {{ choice.label }}
        <kbd v-if="index < 9" class="key">{{ index + 1 }}</kbd>
      </VButton>
    </div>
  </section>
</template>

<style scoped>
.card {
  display: flex;
  flex: none;
  flex-direction: column;
  gap: 10px;
  box-sizing: border-box;
  margin-bottom: var(--vr-space-2);
  padding: 14px var(--vr-space-4);
  background: var(--vr-color-surface-raised);
  border: 1px solid var(--vr-color-border-strong);
  border-radius: var(--vr-radius-xl);
  box-shadow: inset 3px 0 0 var(--vr-status-feedback);
}

.title {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  margin: 0;
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
}

.question-card {
  container-type: inline-size;
  flex: 0 1 auto;
  min-block-size: 0;
  max-block-size: min(80%, 80dvh);
  gap: var(--vr-space-1);
  padding-block: var(--vr-space-2);

}

:global([data-vr-viewport="phone"] .question-card) {
  max-block-size: min(78%, 78dvh);
}

.question-card .title,
.question-card .sub {
  overflow-wrap: anywhere;
  color: var(--vr-color-text-muted);
}

.question-card .icon {
  color: inherit;
}

.introduction {
  margin: 0;
  overflow-wrap: anywhere;
  white-space: pre-wrap;
}

.icon {
  flex: none;
  color: var(--vr-status-feedback);
}

.question-toggle {
  flex: none;
  margin-inline-start: auto;
}

.queue-count {
  flex-shrink: 0;
  white-space: nowrap;
}

.code {
  box-sizing: border-box;
  max-height: min(30dvh, 10em);
  padding: var(--vr-space-1) var(--vr-space-2);
  overflow-x: hidden;
  overflow-y: auto;
  overflow-wrap: anywhere;
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-control);
  white-space: pre-wrap;
  background: var(--vr-color-surface-muted);
  border-radius: var(--vr-radius-chip);
}

.sub {
  margin: 0;
  font-size: var(--vr-font-size-control);
  color: var(--vr-color-text-muted);
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--vr-space-2);
}

.action {
  gap: var(--vr-space-2);
}

.key {
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-key);
  opacity: 0.6;
}
</style>
