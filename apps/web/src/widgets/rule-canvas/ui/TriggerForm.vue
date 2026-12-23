<script setup lang="ts">
import { computed } from 'vue';
import { isSpan, type LocalWebhooks, type RuleProblem } from '../../../entities/rule';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { VInputText, VMessage, VSelect, VSelectButton } from '../../../shared/ui/kit';
import { placeProblems } from '../lib/problems';
import { useWhen } from '../lib/when';
import FilterEditor from './FilterEditor.vue';
import FormField from './FormField.vue';

type Raw = Record<string, unknown>;
type Source = 'any' | 'schedule' | 'webhook' | 'forge';

const props = defineProps<{ trigger: Raw; problems: readonly RuleProblem[]; eventKinds: readonly string[]; nextRunAt: number | null; webhooks?: LocalWebhooks | null; disabled?: boolean }>();
const emit = defineEmits<{ change: [patch: Raw] }>();
const { t } = useI18n();
const when = useWhen();

const SCHEDULE_DUE = 'schedule.due';
const WEBHOOK_CALLED = 'webhook.called';
const FORGE = 'forge.';
const FIELDS = ['on', 'source', 'source.schedule', 'source.schedule.at_ms', 'source.schedule.every', 'source.forge', 'filter', 'min_interval', 'note'];
const placed = computed(() => placeProblems(props.problems, FIELDS));
const record = (value: unknown): Raw => (typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as Raw) : {});
const text = (value: unknown): string => (typeof value === 'string' ? value : '');
const on = computed(() => text(props.trigger.on));

const source = computed<Source>(() => {
  const raw = props.trigger.source;
  if (typeof raw !== 'object' || raw === null) return 'any';
  const [name] = Object.keys(raw);
  return name === 'schedule' || name === 'webhook' || name === 'forge' ? name : 'any';
});
const sourceBody = computed(() => record(record(props.trigger.source)[source.value]));
const sourceOptions = computed(() => [
  { value: 'any', label: t('rules.edit.trigger.any'), testId: 'rule-source-any' },
  { value: 'schedule', label: t('rules.edit.trigger.schedule'), testId: 'rule-source-schedule' },
  { value: 'webhook', label: t('rules.edit.trigger.webhook'), testId: 'rule-source-webhook' },
  { value: 'forge', label: t('rules.edit.trigger.forge'), testId: 'rule-source-forge' },
]);

function patch(next: Raw) {
  if (!props.disabled) emit('change', next);
}

function setSource(next: string | string[] | null) {
  if (props.disabled || next === source.value) return;
  if (next === 'any') patch({ source: 'any' });
  else if (next === 'schedule') patch({ source: { schedule: {} }, on: SCHEDULE_DUE });
  else if (next === 'webhook') patch({ source: { webhook: {} }, on: WEBHOOK_CALLED });
  else if (next === 'forge') patch({ source: { forge: {} }, on: on.value.startsWith(FORGE) ? on.value : (props.eventKinds.find((kind) => kind.startsWith(FORGE)) ?? on.value) });
}

const fixedEvent = computed(() => source.value === 'schedule' || source.value === 'webhook');
const eventOptions = computed(() => {
  const kinds = source.value === 'forge' ? props.eventKinds.filter((kind) => kind.startsWith(FORGE)) : props.eventKinds;
  const options = kinds.map((kind) => ({ value: kind, label: kind }));
  return on.value && !kinds.includes(on.value) ? [...options, { value: on.value, label: on.value }] : options;
});

function setSourceField(key: string, value: unknown) {
  const body = { ...sourceBody.value };
  if (value === undefined) delete body[key];
  else body[key] = value;
  patch({ source: { [source.value]: body } });
}

const pad = (value: number) => String(value).padStart(2, '0');
function localOf(ms: unknown): string {
  if (typeof ms !== 'number') return '';
  const at = new Date(ms);
  return `${at.getFullYear()}-${pad(at.getMonth() + 1)}-${pad(at.getDate())}T${pad(at.getHours())}:${pad(at.getMinutes())}`;
}
function setFirstRun(value: string | undefined) {
  const ms = value ? new Date(value).getTime() : NaN;
  setSourceField('at_ms', Number.isFinite(ms) ? ms : undefined);
}

function spanErrors(value: string, field: string): string[] {
  return [...(value && !isSpan(value) ? [t('rules.edit.spanHint')] : []), ...placed.value.at(field)];
}
const optional = (value: string | undefined) => (value?.trim() ? value.trim() : undefined);
</script>

<template>
  <div class="form" data-testid="rule-trigger-form">
    <p v-for="(error, index) in placed.rest" :key="index" class="error" role="alert" data-testid="rule-field-error">{{ error }}</p>
    <FormField :label="t('rules.edit.trigger.source')" :errors="[...placed.at('source'), ...placed.at('source.schedule')]">
      <VSelectButton :model-value="source" :options="sourceOptions" :label="t('rules.edit.trigger.source')" :disabled="disabled" data-testid="rule-source" @update:model-value="setSource" />
    </FormField>
    <FormField :label="t('rules.edit.event')" :hint="fixedEvent ? t('rules.edit.trigger.setBySource') : undefined" :errors="placed.at('on')" input-id="rule-trigger-on">
      <VInputText v-if="fixedEvent" id="rule-trigger-on" class="mono" :model-value="on" disabled data-testid="rule-trigger-on" />
      <VSelect data-field-grow v-else :model-value="on" input-id="rule-trigger-on" class="mono" :options="eventOptions" option-label="label" option-value="value" :disabled="disabled" data-testid="rule-trigger-on" @update:model-value="patch({ on: $event })" />
    </FormField>

    <template v-if="source === 'schedule'">
      <FormField :label="t('rules.edit.trigger.firstRun')" :errors="placed.at('source.schedule.at_ms')" input-id="rule-trigger-at">
        <VInputText id="rule-trigger-at" type="datetime-local" class="when" :model-value="localOf(sourceBody.at_ms)" :disabled="disabled" data-testid="rule-trigger-at" @update:model-value="setFirstRun" />
      </FormField>
      <FormField :label="t('rules.edit.trigger.every')" :hint="t('rules.edit.trigger.everyHint')" :errors="spanErrors(text(sourceBody.every), 'source.schedule.every')" input-id="rule-trigger-every">
        <VInputText id="rule-trigger-every" class="mono span" :model-value="text(sourceBody.every)" :disabled="disabled" data-testid="rule-trigger-every" @update:model-value="setSourceField('every', optional($event))" />
      </FormField>
      <p v-if="nextRunAt !== null" class="muted">{{ t('rules.nextRun', { time: when(nextRunAt) }) }}</p>
    </template>
    <template v-else-if="source === 'webhook'">
      <VMessage v-if="webhooks && !webhooks.enabled" severity="warn" data-testid="rule-trigger-webhooks-off">{{ t('rules.hook.off') }}</VMessage>
      <VMessage severity="info" data-testid="rule-trigger-webhook">{{ t('rules.edit.trigger.webhookPersonal') }}</VMessage>
    </template>
    <FormField v-else-if="source === 'forge'" :label="t('rules.edit.trigger.project')" :hint="t('rules.edit.optional')" :errors="placed.at('source.forge')" input-id="rule-trigger-project">
      <VInputText id="rule-trigger-project" class="mono" :model-value="text(sourceBody.project)" placeholder="org/app" :disabled="disabled" data-testid="rule-trigger-project" @update:model-value="setSourceField('project', optional($event))" />
    </FormField>

    <FilterEditor :filter="trigger.filter" :label="t('rules.edit.filter.label')" :errors="placed.at('filter')" :disabled="disabled" test-id="rule-trigger-filter" @change="patch({ filter: $event })" />
    <FormField :label="t('rules.edit.trigger.minInterval')" :hint="t('rules.edit.trigger.minIntervalHint')" :errors="spanErrors(text(trigger.min_interval), 'min_interval')" input-id="rule-trigger-interval">
      <VInputText id="rule-trigger-interval" class="mono span" :model-value="text(trigger.min_interval)" :disabled="disabled" data-testid="rule-trigger-interval" @update:model-value="patch({ min_interval: optional($event) })" />
    </FormField>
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

.form .control .when {
  flex: none;
  width: 14em;
}

.muted {
  margin: 0;
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
}

.error {
  margin: 0;
  color: var(--vr-status-crashed);
  font-size: var(--vr-font-size-xs);
  line-height: 1.4;
}
</style>
