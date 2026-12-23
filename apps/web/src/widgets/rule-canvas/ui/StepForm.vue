<script setup lang="ts">
import { computed, shallowRef } from 'vue';
import { isSpan, type RuleProblem, type StepKind } from '../../../entities/rule';
import { useBerth } from '../../../entities/session';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { X } from '../../../shared/ui/icons';
import { VInputText, VSelect, VSelectButton, VTag, VTextarea, vTooltip, VIconButton } from '../../../shared/ui/kit';
import { placeProblems } from '../lib/problems';
import FilterEditor from './FilterEditor.vue';
import FormField from './FormField.vue';

type Raw = Record<string, unknown>;
type Target = 'agent' | 'branch' | 'worktree';
const BRANCH_EXAMPLE = '{{payload.branch}}';

const props = defineProps<{ kind: StepKind; body: Raw; path: string; problems: readonly RuleProblem[]; eventKinds: readonly string[]; thenSteps: number; elseSteps: number; deletable: boolean; disabled?: boolean }>();
const emit = defineEmits<{ change: [patch: Raw] }>();
const { t } = useI18n();
const berth = useBerth();

const FIELDS = ['to', 'text', 'channel', 'options', 'timeout', 'for', 'until', 'until.on', 'until.filter', 'cond', 'then', 'else', 'id', 'note'];
const placed = computed(() => placeProblems(props.problems, FIELDS));
const record = (value: unknown): Raw => (typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as Raw) : {});
const text = (value: unknown): string => (typeof value === 'string' ? value : '');
const set = (key: string, value: unknown) => {
  if (!props.disabled) emit('change', { [key]: value });
};
const setText = (key: string, value: string | undefined) => set(key, value ?? '');
const setOptional = (key: string, value: string | undefined) => set(key, value?.trim() ? value.trim() : undefined);
const id = (field: string) => `rule-step-${props.path}-${field}`;

function spanErrors(field: string): string[] {
  const value = text(props.body[field]);
  return [...(value && !isSpan(value) ? [t('rules.edit.spanHint')] : []), ...placed.value.at(field)];
}

const to = computed(() => record(props.body.to));
const target = computed<Target>(() => ('agent_on_branch' in to.value ? 'branch' : 'new_agent' in to.value ? 'worktree' : 'agent'));
const targetOptions = computed(() => [
  { value: 'agent', label: t('rules.edit.sendPrompt.agent'), testId: 'rule-target-agent' },
  { value: 'branch', label: t('rules.edit.sendPrompt.branch'), testId: 'rule-target-branch' },
  { value: 'worktree', label: t('rules.edit.sendPrompt.worktree'), testId: 'rule-target-worktree' },
]);
const newAgent = computed(() => record(to.value.new_agent));

function setTarget(next: string | string[] | null) {
  if (next === target.value) return;
  if (next === 'agent') set('to', { agent: '' });
  else if (next === 'branch') set('to', { agent_on_branch: '' });
  else if (next === 'worktree') set('to', { new_agent: { worktree: '' } });
}

function withMissing(options: { value: string; label: string }[], current: string) {
  return current && !options.some((option) => option.value === current) ? [...options, { value: current, label: current }] : options;
}
const agentOptions = computed(() => {
  const agents = berth ? [...berth.entities.value.agents.values()].filter((agent) => !agent.archived) : [];
  return withMissing(
    agents.map((agent) => ({ value: agent.id, label: agent.name })),
    text(to.value.agent),
  );
});
const worktreeOptions = computed(() => {
  const worktrees = berth ? [...berth.entities.value.worktrees.values()] : [];
  return withMissing(
    worktrees.map((worktree) => ({ value: worktree.id, label: worktree.branch || worktree.path })),
    text(newAgent.value.worktree),
  );
});

const options = computed(() => (Array.isArray(props.body.options) ? props.body.options.filter((item): item is string => typeof item === 'string') : []));
const answer = shallowRef('');
function addAnswer() {
  if (props.disabled) return;
  const value = answer.value.trim();
  if (!value) return;
  set('options', [...options.value, value]);
  answer.value = '';
}

const waitMode = computed(() => (props.body.until !== undefined ? 'until' : 'for'));
const waitOptions = computed(() => [
  { value: 'for', label: t('rules.edit.wait.for'), testId: 'rule-wait-for' },
  { value: 'until', label: t('rules.edit.wait.until'), testId: 'rule-wait-until' },
]);
const until = computed(() => record(props.body.until));
function setWaitMode(next: string | string[] | null) {
  if (props.disabled || next === waitMode.value) return;
  if (next === 'until') emit('change', { for: undefined, until: { on: '' } });
  else if (next === 'for') emit('change', { until: undefined });
}
const eventOptions = computed(() => withMissing(props.eventKinds.map((kind) => ({ value: kind, label: kind })), text(until.value.on)));
</script>

<template>
  <div class="form" :data-kind="kind" data-testid="rule-step-form">
    <p v-for="(error, index) in placed.rest" :key="index" class="error" role="alert" data-testid="rule-field-error">{{ error }}</p>

    <template v-if="kind === 'send_prompt'">
      <FormField :label="t('rules.edit.sendPrompt.to')" :errors="target === 'branch' ? [] : placed.at('to')">
        <VSelectButton :model-value="target" :options="targetOptions" :label="t('rules.edit.sendPrompt.to')" :disabled="disabled" data-testid="rule-target" @update:model-value="setTarget" />
      </FormField>
      <FormField v-if="target === 'agent'" :label="t('rules.edit.sendPrompt.agent')" :input-id="id('agent')">
        <VSelect data-field-grow :model-value="text(to.agent)" :input-id="id('agent')" :options="agentOptions" option-label="label" option-value="value" :placeholder="t('rules.edit.sendPrompt.pickAgent')" :disabled="disabled" data-testid="rule-target-agent-pick" @update:model-value="set('to', { agent: $event })" />
      </FormField>
      <FormField v-else-if="target === 'branch'" :label="t('rules.edit.sendPrompt.branch')" :hint="t('rules.edit.sendPrompt.branchHint', { example: BRANCH_EXAMPLE })" :errors="placed.at('to')" :input-id="id('branch')">
        <VInputText :id="id('branch')" class="mono" :model-value="text(to.agent_on_branch)" :disabled="disabled" data-testid="rule-target-branch-input" @update:model-value="set('to', { agent_on_branch: $event ?? '' })" />
      </FormField>
      <FormField v-else :label="t('rules.edit.sendPrompt.worktree')" :input-id="id('worktree')">
        <VSelect data-field-grow :model-value="text(newAgent.worktree)" :input-id="id('worktree')" :options="worktreeOptions" option-label="label" option-value="value" :placeholder="t('rules.edit.sendPrompt.pickWorktree')" :disabled="disabled" data-testid="rule-target-worktree-pick" @update:model-value="set('to', { new_agent: { ...newAgent, worktree: $event } })" />
      </FormField>
      <FormField :label="t('rules.edit.text')" :errors="placed.at('text')" :input-id="id('text')">
        <VTextarea :id="id('text')" :model-value="text(body.text)" rows="3" auto-resize :disabled="disabled" data-testid="rule-step-text" @update:model-value="setText('text', $event)" />
      </FormField>
      <p class="muted">{{ t('rules.edit.sendPrompt.where') }}</p>
    </template>

    <template v-else-if="kind === 'post'">
      <FormField :label="t('rules.edit.post.channel')" :errors="placed.at('channel')" :input-id="id('channel')">
        <VInputText :id="id('channel')" class="mono" :model-value="text(body.channel)" :disabled="disabled" data-testid="rule-post-channel" @update:model-value="setText('channel', $event)" />
      </FormField>
      <FormField :label="t('rules.edit.text')" :errors="placed.at('text')" :input-id="id('text')">
        <VTextarea :id="id('text')" :model-value="text(body.text)" rows="3" auto-resize :disabled="disabled" data-testid="rule-step-text" @update:model-value="setText('text', $event)" />
      </FormField>
    </template>

    <template v-else-if="kind === 'ask'">
      <FormField :label="t('rules.edit.ask.question')" :errors="placed.at('text')" :input-id="id('text')">
        <VTextarea :id="id('text')" :model-value="text(body.text)" rows="2" auto-resize :disabled="disabled" data-testid="rule-step-text" @update:model-value="setText('text', $event)" />
      </FormField>
      <FormField :label="t('rules.edit.ask.answers')" :errors="placed.at('options')" :input-id="id('answer')">
        <span v-for="(option, index) in options" :key="index" class="chip" data-testid="rule-ask-option">
          <VTag :value="option" severity="secondary" />
          <VIconButton :label="t('rules.edit.ask.remove', { answer: option })" :disabled="disabled" data-testid="rule-ask-option-remove" @click="set('options', options.filter((_, at) => at !== index))">
            <template #icon><X :size="12" /></template>
          </VIconButton>
        </span>
        <VInputText :id="id('answer')" v-model="answer" class="answer" :placeholder="t('rules.edit.ask.add')" :disabled="disabled" data-testid="rule-ask-add" @keydown.enter.prevent="addAnswer" @blur="addAnswer" />
      </FormField>
      <FormField :label="t('rules.edit.timeout')" :hint="t('rules.edit.ask.timeoutHint')" :errors="spanErrors('timeout')" :input-id="id('timeout')">
        <VInputText :id="id('timeout')" class="mono span" :model-value="text(body.timeout)" :disabled="disabled" data-testid="rule-step-timeout" @update:model-value="setOptional('timeout', $event)" />
      </FormField>
      <p class="muted">{{ t('rules.edit.ask.readBack') }}</p>
    </template>

    <template v-else-if="kind === 'wait'">
      <FormField :label="t('rules.edit.wait.label')">
        <VSelectButton :model-value="waitMode" :options="waitOptions" :label="t('rules.edit.wait.label')" :disabled="disabled" data-testid="rule-wait-mode" @update:model-value="setWaitMode" />
      </FormField>
      <FormField v-if="waitMode === 'for'" :label="t('rules.edit.wait.forLabel')" :errors="spanErrors('for')" :input-id="id('for')">
        <VInputText :id="id('for')" class="mono span" :model-value="text(body.for)" placeholder="10m" :disabled="disabled" data-testid="rule-wait-for-input" @update:model-value="setOptional('for', $event)" />
      </FormField>
      <template v-else>
        <FormField :label="t('rules.edit.event')" :errors="[...placed.at('until'), ...placed.at('until.on')]" :input-id="id('until')">
          <VSelect data-field-grow :model-value="text(until.on)" :input-id="id('until')" class="mono" :options="eventOptions" option-label="label" option-value="value" :placeholder="t('rules.edit.wait.pickEvent')" :disabled="disabled" data-testid="rule-wait-event" @update:model-value="set('until', { ...until, on: $event })" />
        </FormField>
        <FilterEditor :filter="until.filter" :label="t('rules.edit.wait.matching')" :errors="placed.at('until.filter')" :disabled="disabled" test-id="rule-wait-filter" @change="set('until', { ...until, filter: $event })" />
      </template>
      <FormField :label="t('rules.edit.timeout')" :errors="spanErrors('timeout')" :input-id="id('timeout')">
        <VInputText :id="id('timeout')" class="mono span" :model-value="text(body.timeout)" :disabled="disabled" data-testid="rule-step-timeout" @update:model-value="setOptional('timeout', $event)" />
      </FormField>
      <p v-if="text(body.id)" class="muted">{{ t('rules.edit.wait.readBack', { id: text(body.id) }) }}</p>
    </template>

    <template v-else-if="kind === 'if'">
      <FilterEditor :filter="body.cond" :label="t('rules.edit.if.condition')" :errors="placed.at('cond')" required :disabled="disabled" test-id="rule-if-cond" @change="set('cond', $event)" />
      <div class="arms">
        <VTag :value="t('rules.edit.if.thenCount', { count: thenSteps })" severity="secondary" />
        <VTag :value="t('rules.edit.if.elseCount', { count: elseSteps })" severity="secondary" />
      </div>
      <p v-for="(error, index) in [...placed.at('then'), ...placed.at('else')]" :key="`arm${index}`" class="error" role="alert">{{ error }}</p>
      <p class="muted">{{ deletable ? t('rules.edit.if.deleteNote') : t('rules.edit.deleteHasReadOnly') }}</p>
    </template>

    <div class="pair">
      <FormField class="narrow" :label="t('rules.edit.id')" :hint="t('rules.edit.optional')" :errors="placed.at('id')" :input-id="id('id')">
        <VInputText :id="id('id')" class="mono" :model-value="text(body.id)" :disabled="disabled" data-testid="rule-step-id" @update:model-value="setOptional('id', $event)" />
      </FormField>
      <FormField class="wide" :label="t('rules.edit.note')" :errors="placed.at('note')" :input-id="id('note')">
        <VInputText :id="id('note')" :model-value="text(body.note)" :placeholder="t('rules.edit.notePlaceholder')" :disabled="disabled" data-testid="rule-step-note" @update:model-value="setOptional('note', $event)" />
      </FormField>
    </div>
  </div>
</template>

<style scoped>
.form {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
}

.mono {
  font-family: var(--vr-font-mono);
}

.form .control .span {
  flex: none;
  width: 8em;
}

.muted {
  margin: 0;
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
  line-height: 1.4;
}

.error {
  margin: 0;
  color: var(--vr-status-crashed);
  font-size: var(--vr-font-size-xs);
  line-height: 1.4;
}

.chip {
  display: inline-flex;
  align-items: center;
}

.answer {
  flex: 1;
  min-width: 8em;
}

.arms {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.pair {
  display: flex;
  gap: var(--vr-space-2);
}

.narrow {
  flex: 1;
}

.wide {
  flex: 2;
}
</style>
