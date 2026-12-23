<script setup lang="ts">
import { computed, nextTick, reactive, useId, useTemplateRef } from 'vue';
import { Check, Pencil } from '../../../shared/ui/icons';
import { VButton, VTag, VTextarea } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import type { AcpAnswers, AcpQuestion, AcpQuestionForm } from '../model/berth';
import { useDigitKeys } from '../model/digitKey';

const props = withDefaults(defineProps<{ form: AcpQuestionForm; typed: boolean; locked: boolean; sending: boolean; sent: boolean; panelId?: string; shortcuts?: boolean }>(), { shortcuts: true });
const emit = defineEmits<{ submit: [answers: AcpAnswers] }>();

const picked = reactive<Record<string, string[]>>({});
const text = reactive<Record<string, string>>({});
const writing = reactive<Record<string, boolean>>({});
const recommendedMarker = /^\s*\(Recommended\)\s+|\s+\(Recommended\)\s*$/i;
const optionalFollowUp = /^Optional free-form answer to: /i;
const keyboardQuestion = computed(() => {
  const [question] = props.form.questions;
  return props.shortcuts && props.form.questions.length === 1 && !question?.multi_select ? question : undefined;
});

function canWrite(question: AcpQuestion) {
  return props.typed && question.free_text_allowed;
}

function isWriting(question: AcpQuestion) {
  return canWrite(question) && (!question.choices.length || !!writing[question.id]);
}

function isPicked(question: AcpQuestion, value: string) {
  return (!isWriting(question) || question.multi_select) && !!picked[question.id]?.includes(value);
}

const answers = computed<AcpAnswers>(() =>
  Object.fromEntries(
    props.form.questions.map((question) => {
      const typedAnswer = isWriting(question) ? (text[question.id] ?? '').trim() : '';
      const chosen = !isWriting(question) || question.multi_select ? picked[question.id] ?? [] : [];
      return [question.id, typedAnswer ? [...chosen, typedAnswer] : [...chosen]];
    }),
  ),
);
const complete = computed(() => props.form.questions.every((question) => question.optional || answers.value[question.id]?.length));
const canSend = computed(() => !props.locked && complete.value && Object.values(answers.value).some((values) => values.length));

function choose(question: AcpQuestion, value: string) {
  if (props.locked) return;
  if (!question.multi_select) {
    writing[question.id] = false;
    picked[question.id] = [value];
    return;
  }
  const current = picked[question.id] ?? [];
  picked[question.id] = current.includes(value) ? current.filter((entry) => entry !== value) : [...current, value];
}

const id = useId();
const inputId = (index: number) => `${id}-answer-${index}`;
async function toggleWriting(question: AcpQuestion, index: number) {
  if (props.locked) return;
  writing[question.id] = !isWriting(question);
  if (!writing[question.id]) return;
  await nextTick();
  document.getElementById(inputId(index))?.focus();
}

function submit() {
  if (canSend.value) emit('submit', answers.value);
}

const root = useTemplateRef<HTMLElement>('root');
if (props.shortcuts) useDigitKeys(root, () => props.panelId, (index) => {
  const question = keyboardQuestion.value;
  const choice = question?.choices[index];
  if (!question || !choice || props.locked) return false;
  choose(question, choice.value);
  return true;
});
</script>

<template>
  <div ref="root" class="form" data-testid="question-form">
    <div class="question-set">
      <slot name="context" />
      <fieldset v-for="(question, questionIndex) in form.questions" :key="question.id" class="question" :disabled="locked">
        <legend v-if="!optionalFollowUp.test(question.text)" class="text">
          {{ question.text }}
          <span v-if="question.optional" class="hint">{{ t('chat.question.optional') }}</span>
        </legend>
        <div v-if="question.choices.length" class="options">
          <VButton
            v-for="(choice, index) in question.choices"
            :key="choice.value"
            class="option"
            severity="secondary"
            text
            :disabled="locked"
            :aria-pressed="isPicked(question, choice.value)"
            :aria-keyshortcuts="question === keyboardQuestion && index < 9 ? String(index + 1) : undefined"
            data-testid="question-option"
            @click="choose(question, choice.value)"
          >
            <span class="mark" :class="{ square: question.multi_select }" aria-hidden="true">
              <Check v-if="isPicked(question, choice.value)" :size="12" />
            </span>
            <span class="option-content">
              <VTag v-if="recommendedMarker.test(choice.name)" class="recommended" :value="t('chat.question.recommended')" severity="secondary" />
              <span class="option-label">{{ choice.name.replace(recommendedMarker, '') }}</span>
              <span v-if="choice.description" class="hint">{{ choice.description }}</span>
            </span>
            <kbd v-if="question === keyboardQuestion && index < 9" class="key vr-wide-only" aria-hidden="true">{{ index + 1 }}</kbd>
          </VButton>
        </div>
        <VButton v-if="canWrite(question) && question.choices.length" class="custom" size="small" text :aria-expanded="isWriting(question)" :disabled="locked" data-testid="question-write" @click="toggleWriting(question, questionIndex)">
          <Pencil :size="14" aria-hidden="true" />
          {{ t(isWriting(question) ? 'chat.question.hideCustom' : 'chat.question.writeCustom') }}
        </VButton>
        <VTextarea
          v-if="isWriting(question)"
          :id="inputId(questionIndex)"
          v-model="text[question.id]"
          class="free"
          rows="2"
          :disabled="locked"
          :placeholder="t('chat.question.placeholder')"
          :aria-label="t('chat.question.answerTo', { question: question.text.replace(optionalFollowUp, '') })"
          data-testid="question-text"
        />
      </fieldset>
    </div>
    <div class="footer">
      <slot name="status" />
      <VButton
        class="submit"
        size="small"
        :label="t(sending ? 'chat.sending' : sent ? 'chat.question.sent' : 'chat.question.submit')"
        :disabled="!canSend"
        :loading="sending"
        data-testid="question-submit"
        @click="submit"
      />
    </div>
  </div>
</template>

<style scoped>
.form,
.question-set,
.question {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
}

.form,
.question-set {
  min-block-size: 0;
}

.question-set {
  overflow: auto;
  overscroll-behavior: contain;
}

.question {
  flex: none;
  min-width: 0;
  margin: 0;
  padding: 0;
  border: 0;
}

.text {
  float: left;
  box-sizing: border-box;
  width: 100%;
  margin-bottom: var(--vr-space-2);
  padding: 0;
  overflow-wrap: anywhere;
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
  line-height: 1.4;
}

.options {
  display: flex;
  flex-direction: column;
  clear: both;
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-lg);
}

.option.p-button {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr) auto;
  align-items: start;
  gap: var(--vr-space-2);
  width: 100%;
  padding: var(--vr-space-2) var(--vr-space-3);
  color: var(--vr-color-text);
  font-size: var(--vr-font-size-control);
  line-height: 1.45;
  text-align: start;
  white-space: normal;
  border: 0;
  border-radius: 0;
}

.option.p-button:first-child {
  border-start-start-radius: var(--vr-radius-lg);
  border-start-end-radius: var(--vr-radius-lg);
}

.option.p-button:last-child {
  border-end-start-radius: var(--vr-radius-lg);
  border-end-end-radius: var(--vr-radius-lg);
}

.option.p-button + .option {
  border-block-start: 1px solid var(--vr-color-border);
}

.option.p-button[aria-pressed="true"] {
  background: var(--vr-color-nav-active);
}

.option.p-button:focus-visible {
  outline: 2px solid var(--vr-color-focus);
  outline-offset: -2px;
}

.mark {
  display: grid;
  place-items: center;
  box-sizing: border-box;
  width: 1.15em;
  height: 1.15em;
  margin-block-start: .2em;
  border: 1px solid var(--vr-color-border-control);
  border-radius: 50%;
}

.mark.square {
  border-radius: var(--vr-radius-chip);
}

.option[aria-pressed="true"] .mark {
  color: var(--vr-color-accent);
  border-color: var(--vr-color-accent);
}

.option-content {
  display: grid;
  justify-items: start;
  gap: var(--vr-space-1);
  min-width: 0;
  overflow-wrap: anywhere;
}

.option-label,
.hint {
  white-space: pre-wrap;
}

.recommended {
  padding: 0 var(--vr-space-2);
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-2xs);
}

.hint,
.key {
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
  font-weight: 400;
}

.key {
  font-family: var(--vr-font-mono);
}

.custom {
  align-self: flex-start;
}

.free {
  width: 100%;
  min-width: 0;
  max-block-size: 30dvh;
}

.footer {
  display: flex;
  flex: none;
  flex-wrap: wrap;
  align-items: center;
  justify-content: flex-end;
  gap: var(--vr-space-2);
  padding-block: var(--vr-space-1);
}

@container (min-width: 481px) {
  .form, .question-set, .question {
    gap: var(--vr-space-2);
  }

  .text {
    margin-block-end: var(--vr-space-1);
  }
}

@container (max-width: 480px) {
  .options {
    border: 0;
  }

  .option.p-button {
    padding-inline: var(--vr-space-1);
  }
}
</style>
