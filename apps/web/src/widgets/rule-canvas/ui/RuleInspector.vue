<script setup lang="ts">
import { computed, shallowRef, watch } from 'vue';
import { armSize, lineDiff, ruleStatus, shortVersion, splitPath, stepOf, stepsOf, TRIGGER_PATH, withReactionField, withRuleField, withStepFields, withTrigger, type RuleAst, type RuleDraft, type LocalWebhooks, type RuleStep, type ShownRule } from '../../../entities/rule';
import { highlightLines } from '../../../shared/lib/content/highlight';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { ChevronLeft, ChevronRight, Trash2, X } from '../../../shared/ui/icons';
import { VButton, VSelectButton, VTabs, vTooltip } from '../../../shared/ui/kit';
import { KIND_ICON } from '../lib/look';
import type { DraftCheck } from '../model/edit';
import DiffLines from './DiffLines.vue';
import RuleDetail from './RuleDetail.vue';
import RuleForm from './RuleForm.vue';
import RuleControls from './RuleControls.vue';
import RuleStatus from './RuleStatus.vue';
import RuleSwitch from './RuleSwitch.vue';
import StepForm from './StepForm.vue';
import TriggerForm from './TriggerForm.vue';

export type InspectorTab = 'node' | 'rule' | 'yaml' | 'runs';

const props = defineProps<{
  rule: ShownRule;
  ast: RuleAst;
  draft: RuleDraft | null;
  check: DraftCheck | null;
  node: string | null;
  owner: string;
  scopeName: string;
  eventKinds: readonly string[];
  run: string | null;
  followed: string | null;
  canEarlier: boolean;
  canLater: boolean;
  toggle: boolean;
  answer: boolean;
  removable: boolean;
  busy: boolean;
  webhooks: LocalWebhooks | null;
}>();
const emit = defineEmits<{ close: []; edit: [change: (ast: RuleAst) => RuleAst]; move: [delta: -1 | 1]; remove: [target: HTMLElement]; pick: [run: string | null]; toggle: [enabled: boolean]; answer: [allow: boolean]; deleteRule: [target: HTMLElement] }>();
const tab = defineModel<InspectorTab>('tab', { required: true });
const { t } = useI18n();

const record = (value: unknown): Record<string, unknown> => (typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as Record<string, unknown>) : {});
const problems = computed(() => props.check?.result?.problems ?? []);
const problemsOf = (node: string) => problems.value.filter((problem) => problem.node === node);
const trigger = computed(() => props.node === TRIGGER_PATH);
const step = computed(() => (props.node && !trigger.value ? stepOf(props.ast, props.node) : null));

function flatten(steps: RuleStep[]): string[] {
  return steps.flatMap((each) => [each.path, ...flatten(each.thenSteps), ...flatten(each.elseSteps)]);
}
const number = computed(() => (props.node ? flatten(stepsOf(props.ast)).indexOf(props.node) + 1 : 0));
const arm = computed(() => {
  if (!props.node || trigger.value) return null;
  const { seq, index } = splitPath(props.node);
  const name = seq.slice(seq.lastIndexOf('.') + 1);
  return name === 'then' || name === 'else' ? t('rules.edit.inArm', { arm: name, number: index + 1 }) : null;
});
const title = computed(() => {
  if (trigger.value) return t('rules.trigger');
  if (step.value) return t('rules.edit.stepTitle', { number: number.value, kind: step.value.kind });
  return props.rule.name;
});
const icon = computed(() => (trigger.value ? KIND_ICON.trigger : step.value ? KIND_ICON[step.value.kind] : null));

const tabs = computed(() => [
  ...(props.node ? [{ value: 'node', label: trigger.value ? t('rules.trigger') : t('rules.edit.tabs.step'), count: problemsOf(props.node).length, tone: 'danger' as const }] : []),
  { value: 'rule', label: t('rules.edit.tabs.rule'), count: problemsOf('rule').length, tone: 'danger' as const },
  { value: 'yaml', label: t('rules.edit.tabs.yaml') },
  { value: 'runs', label: t('rules.edit.tabs.runs') },
]);
const tabValue = computed({
  get: () => tab.value,
  set: (value: string) => {
    if (value === 'node' || value === 'rule' || value === 'yaml' || value === 'runs') tab.value = value;
  },
});
watch(
  () => props.node,
  (node) => {
    if (!node && tab.value === 'node') tab.value = 'rule';
  },
);

const yamlMode = shallowRef<'draft' | 'changes'>('draft');
const yamlOptions = computed(() => [
  { value: 'draft', label: t('rules.edit.yaml.draft'), testId: 'rule-yaml-draft' },
  { value: 'changes', label: t('rules.edit.yaml.changes', { version: shortVersion(props.draft?.base ?? props.rule.version) }), testId: 'rule-yaml-changes' },
]);
const draftYaml = computed(() => (props.draft ? (props.check?.result?.yaml ?? null) : props.rule.yaml));
const lines = computed(() => (draftYaml.value === null ? [] : highlightLines(draftYaml.value.trimEnd(), 'rule.yaml')));
const changes = computed(() => (props.draft && draftYaml.value !== null ? lineDiff(props.draft.baseYaml, draftYaml.value) : []));

function showChanges() {
  yamlMode.value = 'changes';
  tab.value = 'yaml';
}
defineExpose({ showChanges });
</script>

<template>
  <section class="inspector" :aria-label="title" data-testid="rule-inspector">
    <header class="head">
      <div class="title-row">
        <component :is="icon" v-if="icon" :size="14" class="icon" />
        <h2 class="name">{{ title }}</h2>
        <RuleSwitch v-if="toggle" :rule="rule" :busy="busy" @toggle="emit('toggle', $event)" />
        <VButton v-tooltip="t('rules.detail.close')" text severity="secondary" size="small" :aria-label="t('rules.detail.close')" data-testid="rule-inspector-close" @click="emit('close')">
          <template #icon><X :size="14" /></template>
        </VButton>
      </div>
      <div class="meta">
        <template v-if="arm">{{ arm }}</template>
        <template v-else>
          <RuleStatus :badge="ruleStatus(rule)" />
          <span v-if="node" class="rule-name">{{ rule.name }}</span>
          <span class="mono">{{ rule.scope }}</span>
          <span>{{ t('rules.detail.owner', { owner }) }} · {{ t('rules.detail.version', { version: shortVersion(rule.version) }) }}</span>
        </template>
      </div>
    </header>
    <VTabs v-model="tabValue" class="tabs" :options="tabs" :label="title" test-id="rule-inspector-tab" />
    <div class="body">
      <template v-if="tab === 'node' && trigger">
        <TriggerForm :trigger="record(ast.trigger)" :problems="problemsOf(TRIGGER_PATH)" :event-kinds="eventKinds" :next-run-at="rule.next_run_at" :webhooks="webhooks" @change="(patch) => emit('edit', (current) => withTrigger(current, patch))" />
      </template>
      <template v-else-if="tab === 'node' && step && node">
        <StepForm
          :key="node"
          :kind="step.kind"
          :body="step.body"
          :path="node"
          :problems="problemsOf(node)"
          :event-kinds="eventKinds"
          :then-steps="armSize(ast, node, 'then')"
          :else-steps="armSize(ast, node, 'else')"
          @change="(patch) => emit('edit', (current) => withStepFields(current, node as string, patch))"
        />
      </template>
      <template v-else-if="tab === 'rule'">
        <RuleControls :rule="rule" :answer="answer" :remove="removable" :busy="busy" @answer="emit('answer', $event)" @remove="emit('deleteRule', $event)" />
        <RuleForm
          :ast="ast"
          :scope-name="scopeName"
          :problems="problemsOf('rule')"
          @rule="(key, value) => emit('edit', (current) => withRuleField(current, key, value))"
          @reaction="(key, value) => emit('edit', (current) => withReactionField(current, key, value))"
        />
      </template>
      <template v-else-if="tab === 'yaml'">
        <VSelectButton v-if="draft" v-model="yamlMode" :options="yamlOptions" :label="t('rules.edit.tabs.yaml')" data-testid="rule-yaml-mode" />
        <p v-if="draft && draftYaml === null" class="muted" data-testid="rule-yaml-pending">{{ check?.failure ?? t('rules.edit.checking') }}</p>
        <DiffLines v-else-if="draft && yamlMode === 'changes'" :lines="changes" test-id="rule-yaml-diff" />
        <pre v-else class="yaml" data-testid="rule-draft-yaml"><code><span v-for="(line, index) in lines" :key="index" class="line"><span class="number">{{ index + 1 }}</span><span v-html="line" /></span></code></pre>
        <p class="muted">{{ draft ? t('rules.edit.yaml.readOnly') : t('rules.edit.yaml.published') }}</p>
      </template>
      <RuleDetail v-else class="runs" :rule="rule" :owner="owner" :run="run" :followed="followed" runs-only @close="emit('close')" @pick="emit('pick', $event)" />
    </div>
    <footer v-if="tab === 'node' && step" class="foot">
      <VButton severity="secondary" size="small" :label="t('rules.edit.earlier')" :disabled="!canEarlier" data-testid="rule-inspector-earlier" @click="emit('move', -1)">
        <template #icon><ChevronLeft :size="13" /></template>
      </VButton>
      <VButton severity="secondary" size="small" :label="t('rules.edit.later')" :disabled="!canLater" data-testid="rule-inspector-later" @click="emit('move', 1)">
        <template #icon><ChevronRight :size="13" /></template>
      </VButton>
      <span class="spacer" />
      <VButton text severity="danger" size="small" :label="t('rules.edit.deleteStep')" data-testid="rule-inspector-delete" @click="emit('remove', $event.currentTarget as HTMLElement)">
        <template #icon><Trash2 :size="13" /></template>
      </VButton>
    </footer>
  </section>
</template>

<style scoped>
.inspector {
  display: flex;
  flex-direction: column;
  min-height: 0;
  background: var(--vr-color-surface);
}

.head {
  display: flex;
  flex: none;
  flex-direction: column;
  gap: 4px;
  padding: 10px 8px 8px var(--vr-space-4);
}

.title-row {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
}

.icon {
  flex: none;
  color: var(--vr-color-text-muted);
}

.name {
  flex: 1;
  min-width: 0;
  margin: 0;
  overflow: hidden;
  font-size: var(--vr-font-size-title);
  font-weight: 600;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.meta {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-2);
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
}

.rule-name {
  font-weight: 600;
}

.mono {
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-note);
}

.tabs {
  flex: none;
}

.body {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: var(--vr-space-3);
  min-height: 0;
  overflow: auto;
  padding: var(--vr-space-3) var(--vr-space-4) var(--vr-space-4);
}

.runs {
  margin: calc(-1 * var(--vr-space-3)) calc(-1 * var(--vr-space-4)) calc(-1 * var(--vr-space-4));
}

.muted {
  margin: 0;
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
  line-height: 1.4;
}

.yaml {
  flex: none;
  margin: 0;
  overflow: auto;
  padding: 6px 0;
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-lg);
  background: var(--vr-color-surface-sunken);
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-note);
  line-height: 1.5;
}

.line {
  display: flex;
  white-space: pre;
}

.number {
  flex: none;
  width: 2.6em;
  padding-right: 0.8em;
  color: var(--vr-color-text-subtle);
  text-align: right;
  user-select: none;
}

.foot {
  display: flex;
  flex: none;
  align-items: center;
  gap: 6px;
  padding: var(--vr-space-2) 12px;
  border-top: 1px solid var(--vr-color-border);
}

.spacer {
  flex: 1;
}
</style>
