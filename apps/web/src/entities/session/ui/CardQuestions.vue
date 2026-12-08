<script setup lang="ts">
import { computed, onBeforeUnmount, shallowRef, watch } from 'vue';
import { VButton, VInputText, VRowButton, VTextarea, vTooltip } from '../../../shared/ui/kit';
import { ChevronDown, ChevronRight } from '../../../shared/ui/icons';
import { t } from '../../../shared/lib/i18n/i18n';
import type { CardForm, CardQuestion } from '../model/channels';

const props = defineProps<{ form: CardForm; disabled: boolean }>();
const emit = defineEmits<{ send: [answer: string] }>();

const AUTO_ADVANCE_MS = 200;
const MAX_SHORTCUTS = 9;

function recommendedIndex(question: CardQuestion): number | null {
  const wanted = question.recommendation.trim();
  if (!wanted) return null;
  const exact = question.options.findIndex((option) => option.trim().toLowerCase() === wanted.toLowerCase());
  if (exact >= 0) return exact;
  const lead = /^\(?([A-Za-z]|\d{1,2})(?:[:.)]|$)/.exec(wanted)?.[1];
  if (!lead) return null;
  const index = /\d/.test(lead) ? Number(lead) - 1 : lead.toUpperCase().charCodeAt(0) - 65;
  return index >= 0 && index < question.options.length ? index : null;
}

const recommended = computed(() => props.form.questions.map(recommendedIndex));
const picks = shallowRef<(number | null)[]>([]);
const customs = shallowRef<string[]>([]);
const overrides = shallowRef<string[]>([]);
const step = shallowRef(0);
const collapsed = shallowRef(false);
let advanceTimer: ReturnType<typeof setTimeout> | undefined;

watch(
  () => props.form,
  (form) => {
    picks.value = [...recommended.value];
    customs.value = form.questions.map(() => '');
    overrides.value = form.decisions.map(() => '');
    step.value = 0;
  },
  { immediate: true },
);

const total = computed(() => props.form.questions.length);
const onDecisions = computed(() => step.value >= total.value);
const active = computed(() => (onDecisions.value ? null : (props.form.questions[step.value] ?? null)));
const custom = computed(() => customs.value[step.value] ?? '');
const customActive = computed(() => custom.value.trim().length > 0);

const flat = (value: string) => value.replace(/\s+/g, ' ').trim();

function answerOf(index: number): string | null {
  const question = props.form.questions[index];
  if (!question) return null;
  const own = flat(customs.value[index] ?? '');
  if (own) return own;
  const pick = picks.value[index];
  return pick === null || pick === undefined ? null : (question.options[pick] ?? null);
}

function changed(index: number): boolean {
  const own = flat(customs.value[index] ?? '');
  const question = props.form.questions[index];
  if (own) return own.toLowerCase() !== question?.recommendation.trim().toLowerCase();
  return picks.value[index] !== null && picks.value[index] !== recommended.value[index];
}

const summary = computed(() => props.form.questions.map((question, index) => ({ index, question: question.question, answer: answerOf(index) ?? question.recommendation, changed: changed(index) })));

function setAt<T>(list: T[], index: number, value: T): T[] {
  const next = [...list];
  next[index] = value;
  return next;
}

function clearTimer() {
  if (advanceTimer !== undefined) clearTimeout(advanceTimer);
  advanceTimer = undefined;
}

function go(to: number) {
  clearTimer();
  step.value = Math.max(0, Math.min(to, total.value));
}

function pick(index: number) {
  if (props.disabled || !active.value || index >= active.value.options.length) return;
  picks.value = setAt(picks.value, step.value, index);
  customs.value = setAt(customs.value, step.value, '');
  clearTimer();
  const from = step.value;
  advanceTimer = setTimeout(() => {
    advanceTimer = undefined;
    if (step.value === from) go(from + 1);
  }, AUTO_ADVANCE_MS);
}

const editable = (target: EventTarget | null) => target instanceof HTMLElement && (target.isContentEditable || target.closest('input, textarea, select, [contenteditable="true"]') !== null);

function onKeydown(event: KeyboardEvent) {
  if (event.defaultPrevented || event.metaKey || event.ctrlKey || event.altKey || collapsed.value || !active.value) return;
  if (editable(event.target)) return;
  const digit = Number.parseInt(event.key, 10);
  if (Number.isNaN(digit) || digit < 1 || digit > Math.min(active.value.options.length, MAX_SHORTCUTS)) return;
  event.preventDefault();
  if (!event.repeat) pick(digit - 1);
}

function onCustomKeydown(event: KeyboardEvent) {
  if (event.key !== 'Enter' || event.shiftKey || event.isComposing) return;
  event.preventDefault();
  if (customActive.value) go(step.value + 1);
}

function send(approved: boolean) {
  if (props.disabled) return;
  const lines = [approved ? 'approve' : 'reject'];
  props.form.questions.forEach((_, index) => {
    const answer = answerOf(index);
    if (answer && changed(index)) lines.push(`Q${index + 1}: ${answer}`);
  });
  overrides.value.forEach((text, index) => {
    const own = flat(text);
    if (own) lines.push(`D${index + 1}: ${own}`);
  });
  emit('send', lines.join('\n'));
}

onBeforeUnmount(clearTimer);
</script>

<template>
  <div class="form" tabindex="-1" data-testid="card-questions" :data-step="onDecisions ? 'decisions' : String(step + 1)" @keydown="onKeydown">
    <VRowButton v-tooltip="collapsed ? t('attention.channel.request.form.expand') : t('attention.channel.request.form.collapse')" class="head" density="compact" :aria-expanded="!collapsed" data-testid="card-questions-toggle" @click="collapsed = !collapsed">
      <template #leading><component :is="collapsed ? ChevronRight : ChevronDown" :size="14" /></template>
      <span class="head-line">
        <span class="label">{{ onDecisions ? t('attention.channel.request.form.decisions') : t('attention.channel.request.form.question') }}</span>
        <span v-if="collapsed && active" class="peek">{{ active.question }}</span>
      </span>
      <template v-if="total > 0" #trailing><span class="count" data-testid="card-questions-count">{{ Math.min(step + 1, total + 1) }}/{{ total + 1 }}</span></template>
    </VRowButton>
    <template v-if="!collapsed">
      <div v-if="active" class="body">
        <p class="question" data-testid="card-questions-text">{{ active.question }}</p>
        <div class="options" role="group" :aria-label="active.question">
          <VRowButton
            v-for="(option, index) in active.options"
            :key="`${step}:${index}`"
            class="option"
            density="compact"
            align="start"
            :aria-pressed="!customActive && picks[step] === index"
            :disabled="disabled"
            data-testid="card-questions-option"
            @click="pick(index)"
          >
            <template #leading><span class="radio" :data-checked="!customActive && picks[step] === index ? 'true' : 'false'" aria-hidden="true" /></template>
            <span class="option-text">{{ option }}</span>
            <template #trailing>
              <span v-if="recommended[step] === index" class="hint" data-testid="card-questions-recommended">{{ t('attention.channel.request.form.recommended') }}</span>
              <kbd v-if="index < MAX_SHORTCUTS" class="key">{{ index + 1 }}</kbd>
            </template>
          </VRowButton>
        </div>
        <p v-if="active.why || (recommended[step] === null && active.recommendation)" class="why">
          <template v-if="recommended[step] === null && active.recommendation">{{ t('attention.channel.request.form.recommendation', { answer: active.recommendation }) }} </template>{{ active.why }}
        </p>
        <VTextarea
          :model-value="custom"
          class="custom"
          rows="1"
          auto-resize
          :disabled="disabled"
          :placeholder="t('attention.channel.request.form.customPlaceholder')"
          :aria-label="t('attention.channel.request.form.customPlaceholder')"
          data-testid="card-questions-custom"
          @update:model-value="(value: string | undefined) => (customs = setAt(customs, step, value ?? ''))"
          @keydown="onCustomKeydown"
        />
      </div>
      <div v-else class="body">
        <ol class="summary" data-testid="card-questions-summary">
          <li v-for="row in summary" :key="row.index" :data-changed="row.changed ? 'true' : 'false'">
            <VRowButton class="summary-row" density="compact" align="start" :disabled="disabled" @click="go(row.index)">
              <template #leading><span class="summary-n">Q{{ row.index + 1 }}</span></template>
              <span class="summary-answer">{{ row.answer }}</span>
            </VRowButton>
          </li>
        </ol>
        <div v-for="(decision, index) in form.decisions" :key="index" class="decision" data-testid="card-questions-decision">
          <p class="decision-text"><span class="summary-n">D{{ index + 1 }}</span> {{ decision.decision }}</p>
          <p v-if="decision.why" class="why">{{ decision.why }}</p>
          <VInputText
            :model-value="overrides[index] ?? ''"
            size="small"
            class="override"
            :disabled="disabled"
            :placeholder="t('attention.channel.request.form.overridePlaceholder')"
            :aria-label="t('attention.channel.request.form.overridePlaceholder')"
            data-testid="card-questions-override"
            @update:model-value="(value: string | undefined) => (overrides = setAt(overrides, index, value ?? ''))"
          />
        </div>
      </div>
      <div class="nav">
        <VButton size="small" text severity="secondary" :disabled="disabled || step === 0" :label="t('attention.channel.request.form.back')" data-testid="card-questions-back" @click="go(step - 1)" />
        <span class="spacer" />
        <VButton v-if="!onDecisions" size="small" severity="secondary" :disabled="disabled" :label="t('attention.channel.request.form.next')" data-testid="card-questions-next" @click="go(step + 1)" />
        <template v-else>
          <VButton size="small" severity="secondary" :disabled="disabled" :label="t('attention.channel.request.form.reject')" data-testid="card-questions-reject" @click="send(false)" />
          <VButton size="small" :disabled="disabled" :label="t('attention.channel.request.form.approve')" data-testid="card-questions-approve" @click="send(true)" />
        </template>
      </div>
    </template>
  </div>
</template>

<style scoped>
.form {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-1);
  width: 100%;
  min-width: 0;
  padding: var(--vr-space-1) var(--vr-space-2) var(--vr-space-2);
  background: var(--vr-color-surface);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-md);
  outline: none;
}

.form:focus-visible {
  border-color: var(--vr-color-focus);
}

.head {
  color: var(--vr-color-text-muted);
}

.head-line {
  display: flex;
  gap: var(--vr-space-2);
  min-width: 0;
}

.label {
  flex: none;
}

.peek {
  min-width: 0;
  overflow: hidden;
  color: var(--vr-color-text-subtle);
  white-space: nowrap;
  text-overflow: ellipsis;
}

.count {
  font-variant-numeric: tabular-nums;
}

.body {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-1);
  min-width: 0;
}

.question {
  margin: 0;
  font-size: var(--vr-font-size-label);
  overflow-wrap: anywhere;
  white-space: pre-wrap;
}

.options {
  display: flex;
  flex-direction: column;
}

.option {
  font-size: var(--vr-font-size-label);
  color: var(--vr-color-text-muted);
}

.option[aria-pressed='true'] {
  color: var(--vr-color-text);
}

.radio {
  display: block;
  box-sizing: border-box;
  flex: none;
  margin-top: 2px;
  width: 14px;
  height: 14px;
  border: 1px solid var(--vr-color-border-strong);
  border-radius: 50%;
}

.radio[data-checked='true'] {
  background: var(--vr-color-accent);
  border-color: var(--vr-color-accent);
  box-shadow: inset 0 0 0 3px var(--vr-color-surface);
}

.option-text {
  flex: 1;
  min-width: 0;
  overflow-wrap: anywhere;
}

.hint {
  flex: none;
  font-size: var(--vr-font-size-2xs);
  color: var(--vr-color-success);
}

.key {
  flex: none;
  min-width: 18px;
  padding: 0 var(--vr-space-1);
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-2xs);
  color: var(--vr-color-text-subtle);
  text-align: center;
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-sm);
}

.why {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
  overflow-wrap: anywhere;
  white-space: pre-wrap;
}

.custom {
  width: 100%;
  font-size: var(--vr-font-size-label);
}

.summary {
  display: flex;
  flex-direction: column;
  padding: 0;
  margin: 0;
  list-style: none;
}

.summary-row {
  color: var(--vr-color-text-muted);
}

.summary li[data-changed='true'] .summary-row {
  color: var(--vr-color-text);
}

.summary-n {
  flex: none;
  font-family: var(--vr-font-mono);
  color: var(--vr-color-text-subtle);
}

.summary-answer {
  min-width: 0;
  overflow-wrap: anywhere;
}

.decision {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.decision-text {
  margin: 0;
  font-size: var(--vr-font-size-label);
  overflow-wrap: anywhere;
}

.override {
  width: 100%;
}

.nav {
  display: flex;
  gap: var(--vr-space-2);
  align-items: center;
}

.spacer {
  flex: 1;
}
</style>
