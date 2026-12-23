<script setup lang="ts">
import { computed } from 'vue';
import type { RuleProblem } from '../../../entities/rule';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { VInputText, VSelect, VTextarea } from '../../../shared/ui/kit';
import { placeProblems } from '../lib/problems';
import FormField from './FormField.vue';

type Raw = Record<string, unknown>;

const props = defineProps<{ ast: Raw; scopeName: string; problems: readonly RuleProblem[]; disabled?: boolean }>();
const emit = defineEmits<{ rule: [key: string, value: unknown]; reaction: [key: string, value: unknown] }>();
const { t } = useI18n();

const setRule = (key: string, value: unknown) => {
  if (!props.disabled) emit('rule', key, value);
};
const setReaction = (key: string, value: unknown) => {
  if (!props.disabled) emit('reaction', key, value);
};

const FIELDS = ['name', 'note', 'scope', 'reaction.on_error', 'reaction.on_restart', 'reaction.concurrency'];
const placed = computed(() => placeProblems(props.problems, FIELDS));
const text = (value: unknown): string => (typeof value === 'string' ? value : '');
const reaction = computed<Raw>(() => (typeof props.ast.reaction === 'object' && props.ast.reaction !== null ? (props.ast.reaction as Raw) : {}));

const onError = computed(() => [
  { value: 'notify_owner', label: t('rules.edit.rule.notifyOwner') },
  { value: 'stop', label: t('rules.edit.rule.stop') },
]);
const onRestart = computed(() => [
  { value: 'resume', label: t('rules.edit.rule.resume') },
  { value: 'abandon', label: t('rules.edit.rule.abandon') },
]);
const concurrency = computed(() => [
  { value: 'single', label: t('rules.edit.rule.single') },
  { value: 'queue', label: t('rules.edit.rule.queue') },
]);
</script>

<template>
  <div class="form" data-testid="rule-rule-form">
    <p v-for="(error, index) in placed.rest" :key="index" class="error" role="alert" data-testid="rule-field-error">{{ error }}</p>
    <FormField :label="t('rules.edit.rule.name')" :hint="t('rules.edit.rule.nameHint')" :errors="placed.at('name')" input-id="rule-name">
      <VInputText id="rule-name" :model-value="text(ast.name)" :disabled="disabled" data-testid="rule-name" @update:model-value="setRule('name', $event ?? '')" />
    </FormField>
    <FormField :label="t('rules.edit.note')" :errors="placed.at('note')" input-id="rule-note">
      <VTextarea id="rule-note" :model-value="text(ast.note)" rows="2" auto-resize :disabled="disabled" data-testid="rule-note" @update:model-value="setRule('note', $event?.trim() ? $event : undefined)" />
    </FormField>
    <FormField :label="t('rules.edit.rule.scope')" :hint="t('rules.edit.rule.scopeHint')" :errors="placed.at('scope')" input-id="rule-scope">
      <VInputText id="rule-scope" :model-value="scopeName" disabled data-testid="rule-scope" />
    </FormField>
    <div class="pair">
      <FormField :label="t('rules.edit.rule.onError')" :errors="placed.at('reaction.on_error')" input-id="rule-on-error">
        <VSelect data-field-grow :model-value="text(reaction.on_error) || 'notify_owner'" input-id="rule-on-error" :options="onError" option-label="label" option-value="value" :disabled="disabled" data-testid="rule-on-error" @update:model-value="setReaction('on_error', $event)" />
      </FormField>
      <FormField :label="t('rules.edit.rule.onRestart')" :errors="placed.at('reaction.on_restart')" input-id="rule-on-restart">
        <VSelect data-field-grow :model-value="text(reaction.on_restart) || 'resume'" input-id="rule-on-restart" :options="onRestart" option-label="label" option-value="value" :disabled="disabled" data-testid="rule-on-restart" @update:model-value="setReaction('on_restart', $event)" />
      </FormField>
    </div>
    <FormField :label="t('rules.edit.rule.concurrency')" :errors="placed.at('reaction.concurrency')" input-id="rule-concurrency">
      <VSelect data-field-grow :model-value="text(reaction.concurrency) || 'single'" input-id="rule-concurrency" :options="concurrency" option-label="label" option-value="value" :disabled="disabled" data-testid="rule-concurrency" @update:model-value="setReaction('concurrency', $event)" />
    </FormField>
  </div>
</template>

<style scoped>
.form {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
}

.pair {
  display: flex;
  gap: var(--vr-space-2);
}

.pair > * {
  flex: 1;
  min-width: 0;
}

.error {
  margin: 0;
  color: var(--vr-status-crashed);
  font-size: var(--vr-font-size-xs);
  line-height: 1.4;
}
</style>
