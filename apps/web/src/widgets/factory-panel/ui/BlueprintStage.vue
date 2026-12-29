<script lang="ts">
import type { Assignment, Exit, Reviewer, Stage } from '../model/blueprint';

const agentDrafts = new WeakMap<Stage, { agent?: Assignment; fallback?: Assignment }>();
const panelDrafts = new WeakMap<Stage, Reviewer[]>();
const limitTargets = new WeakMap<Exit, string>();
</script>

<script setup lang="ts">
import { computed, nextTick, ref, shallowRef, watch } from 'vue';
import { useProjectScope } from '../model/project-scope';
import BlueprintAssignment from './BlueprintAssignment.vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { ArrowDown, ArrowUp, Trash2 } from '../../../shared/ui/icons';
import { VButton, VIconButton, VInputText, VMultiSelect, VSelect, VTextarea } from '../../../shared/ui/kit';
import { runnerInputs } from '../model/blueprint';
import BlueprintCondition from './BlueprintCondition.vue';

const props = defineProps<{ stage: Stage; reports: Stage[]; library: Stage[]; stages: string[]; states: string[]; exitIndex?: number | null; single: boolean }>();
const entries = ref<HTMLElement>();
const keys = new WeakMap<Exit, symbol>();
function exitKey(exit: Exit) {
  const key = keys.get(exit) ?? Symbol();
  keys.set(exit, key);
  return key;
}

const deleted = shallowRef<{ index: number; exit: Exit }>();
const hints = computed(() => props.stage['x-berth']);
const reviewers = computed(() => hints.value?.reviewers);
const sandbox = computed(() => hints.value?.isolation === 'sandbox');
const machine = useProjectScope()?.personalMachine;
const machines = computed(() => [
  { label: t('factory.flow.auto'), value: '' },
  ...(machine?.value ? [{ label: machine.value, value: machine.value }] : []),
]);
const actions = computed(() => [
  ...(props.stage.state ? [{ label: t('factory.inspector.move'), value: 'to' }] : []),
  { label: t('factory.inspector.ask'), value: 'ask' },
  { label: t('factory.inspector.stay'), value: 'stay' },
]);

function setHints(values: Partial<NonNullable<Stage['x-berth']>>) {
  const next = { ...hints.value, ...values };
  props.stage['x-berth'] = Object.values(next).some(v => v !== undefined) ? next : undefined;
}

function parallel(enabled: boolean) {
  const stage = props.stage;
  if (enabled === !!reviewers.value) return;
  if (reviewers.value) {
    panelDrafts.set(stage, reviewers.value);
    const first = reviewers.value[0];
    const draft = agentDrafts.get(stage) ?? {
      agent: first && { harness: first.harness, model: first.model, effort: first.effort, profile: first.profile },
    };
    return setHints({ ...draft, reviewers: undefined });
  }
  agentDrafts.set(stage, { agent: hints.value?.agent, fallback: hints.value?.fallback });
  const first = hints.value?.agent ?? { harness: 'codex' };
  const role = stage.role;
  setHints({ agent: undefined, fallback: undefined, reviewers: panelDrafts.get(stage) ?? [{ ...first, role }, { harness: first.harness === 'claude' ? 'codex' : 'claude', role }] });
}

function updateReviewer(index: number, target?: Assignment) {
  const reviewer = reviewers.value?.[index];
  if (target && reviewer && reviewers.value) reviewers.value[index] = { ...target, role: reviewer.role };
}

function limit(exit: Exit, value?: string) {
  exit.rounds = value ? Number(value) : undefined;
  const hints = exit['x-berth'];
  if (!exit.rounds && hints?.on_exhausted) {
    limitTargets.set(exit, hints.on_exhausted);
    delete hints.on_exhausted;
  } else if (exit.rounds && hints && limitTargets.has(exit)) {
    hints.on_exhausted = limitTargets.get(exit);
    limitTargets.delete(exit);
  }
}

function setAction(exit: Exit, action: 'to' | 'ask' | 'stay') {
  delete exit.to;
  delete exit.ask;
  delete exit.stay;
  if (action === 'to') exit.to = props.states.find(id => id !== props.stage.state) ?? '';
  else {
    limit(exit);
    exit[action] = true;
  }
}

async function reveal(index?: number | null) {
  if (index == null) return;
  await nextTick();
  const entry = entries.value?.children[index];
  if (entry instanceof HTMLDetailsElement) {
    entry.open = true;
    entry.scrollIntoView({ block: 'nearest' });
  }
}
watch(() => [props.exitIndex, props.stage.exits.length], () => reveal(props.exitIndex), { immediate: true });

function addExit() {
  const exits = props.stage.exits;
  const fallback = exits.findIndex(exit => !exit.when);
  const index = fallback < 0 ? exits.length : fallback;
  const exit: Exit = { ask: true };
  if (fallback >= 0) exit.when = { field: 'status', in: [] };
  exits.splice(index, 0, exit);
  void reveal(index);
}

function move(index: number, delta: number) {
  const exits = props.stage.exits;
  const [exit] = exits.splice(index, 1);
  if (exit) exits.splice(index + delta, 0, exit);
  void reveal(index + delta);
}
</script>

<template>
  <label class="vr-form-field">
    <span>{{ t('factory.inspector.role') }} · {{ stage.id }}</span>
    <VInputText v-model="stage.role" required placeholder="jig:implementer" data-testid="factory-stage-role" />
  </label>
  <template v-if="!single">
    <label v-if="stage['x-collector']" class="vr-form-field">
      <span>{{ t('factory.flow.run') }}</span>
      <VSelect :model-value="!!reviewers" option-label="label" option-value="value" data-testid="factory-stage-mode"
        :options="[{ value: false, label: t('factory.editor.work') }, { value: true, label: t('factory.flow.parallel') }]" @update:model-value="parallel" />
    </label>
    <label class="vr-form-field">
      <span>{{ t('factory.preview.machine') }}</span>
      <VSelect :model-value="hints?.machine ?? ''" :options="machines" option-label="label" option-value="value"
        :placeholder="hints?.machine || t('factory.flow.auto')" data-testid="factory-stage-machine"
        @update:model-value="setHints({ machine: $event || undefined })" />
    </label>
    <small v-if="stage.inputs.includes('worktree')">{{ t('factory.flow.sameMachine') }}</small>
    <label class="vr-form-field">
      <span>{{ t('factory.flow.isolation') }}</span>
      <VSelect :model-value="hints?.isolation ?? 'host'" :options="['host']" :placeholder="hints?.isolation"
        :disabled="!hints?.isolation || hints.isolation === 'host'" data-testid="factory-stage-isolation" @update:model-value="setHints({ isolation: $event })" />
    </label>
    <small>{{ t('factory.flow.personalHost') }}</small>
  </template>
  <template v-if="reviewers && !single">
    <small>{{ t('factory.flow.collectorHint') }}</small>
    <div v-for="(reviewer, i) in reviewers" :key="i" class="fields reviewer">
      <label class="vr-form-field">
        <span>{{ t('factory.inspector.role') }} {{ i + 1 }}</span>
        <VInputText v-model="reviewer.role" :data-testid="'factory-reviewer-role-' + i" />
      </label>
      <BlueprintAssignment :target="reviewer" required :accounts="!sandbox" :prefix="'factory-reviewer-' + i" :label="t('factory.preview.agent')" @change="updateReviewer(i, $event)" />
      <VButton v-if="reviewers.length > 2" text size="small" :label="t('router.remove')" @click="reviewers.splice(i, 1)" />
    </div>
    <VButton v-if="reviewers.length < 3" severity="secondary" :label="t('factory.flow.addReviewer')" data-testid="factory-add-reviewer"
      @click="reviewers.push({ role: stage.role, harness: 'grok' })" />
  </template>
  <template v-else>
    <BlueprintAssignment :target="hints?.agent" :label="t('factory.inspector.agent')" prefix="factory-stage" :accounts="!single && !sandbox" @change="setHints({ agent: $event })" />
    <small v-if="single && hints?.agent">{{ t('factory.inspector.agentHint') }}</small>
    <BlueprintAssignment v-if="!single" :target="hints?.fallback" :label="t('factory.flow.backup')" prefix="factory-fallback" :accounts="!sandbox" @change="setHints({ fallback: $event })" />
  </template>
  <details>
    <summary>{{ t('factory.inspector.contract') }}</summary>
    <div class="fields">
      <label class="vr-form-field">
        <span>{{ t('factory.inspector.instructions') }}</span>
        <VTextarea v-model="stage.description" rows="3" />
      </label>
      <label class="vr-form-field">
        <span>{{ t('factory.inspector.report') }}</span>
        <VInputText v-model="stage.report" required data-testid="factory-stage-report" />
      </label>
      <label class="vr-form-field">
        <span>{{ t('factory.inspector.inputs') }}</span>
        <VMultiSelect v-model="stage.inputs" :aria-label="t('factory.inspector.inputs')" filter
          :options="[...runnerInputs, ...stages]" />
      </label>
      <label class="vr-form-field">
        <span>{{ t('factory.inspector.readers') }}</span>
        <VMultiSelect :model-value="stage.readers" :aria-label="t('factory.inspector.readers')" :options="stages"
          :placeholder="t('factory.inspector.all')" filter @update:model-value="stage.readers = $event.length ? $event : undefined" />
      </label>
    </div>
  </details>
  <div class="row">
    <strong>{{ t('factory.inspector.exits') }}</strong>
    <VButton size="small" text :label="t('factory.inspector.addExit')" data-testid="factory-add-exit" @click="addExit" />
  </div>
  <small>{{ t('factory.inspector.order') }}</small>
  <div ref="entries">
    <details v-for="(exit, i) in stage.exits" :key="exitKey(exit)" :class="{ selected: i === exitIndex }" :data-testid="'factory-exit-' + i">
      <summary>
        {{ i + 1 }}. {{ exit.when?.in.join(' / ') ?? t('factory.inspector.always') }}
        → {{ exit.to ?? t(exit.ask ? 'factory.inspector.ask' : 'factory.inspector.stay') }}
        <strong v-if="exit.rounds"> ×{{ exit.rounds }}</strong>
      </summary>
      <div class="fields">
        <div class="row">
          <VSelect :model-value="exit.ask ? 'ask' : exit.stay ? 'stay' : 'to'" :options="actions" option-label="label"
            option-value="value" :aria-label="t('factory.inspector.action')" @update:model-value="setAction(exit, $event)" />
          <VIconButton :disabled="i === 0" :label="t('router.moveUp')" @click="move(i, -1)"><template #icon><ArrowUp :size="14" /></template></VIconButton>
          <VIconButton :disabled="i === stage.exits.length - 1" :label="t('router.moveDown')" @click="move(i, 1)"><template #icon><ArrowDown :size="14" /></template></VIconButton>
          <VIconButton :disabled="stage.exits.length === 1" :label="t('router.remove')" @click="deleted = { index: i, exit }; stage.exits.splice(i, 1)">
            <template #icon><Trash2 :size="14" /></template>
          </VIconButton>
        </div>
        <template v-if="exit.to !== undefined">
          <label class="vr-form-field">
            <span>{{ t('factory.inspector.target') }}</span>
            <VSelect v-model="exit.to" :options="states.filter(id => single || id !== stage.state)" :aria-label="t('factory.inspector.target')" :data-testid="'factory-exit-to-' + i" />
          </label>
          <label class="vr-form-field">
            <span>{{ t('factory.inspector.rounds') }}</span>
            <VInputText :model-value="exit.rounds?.toString()" type="number" min="1" max="4294967295" step="1"
              :placeholder="t('factory.inspector.unlimited')" :data-testid="'factory-exit-rounds-' + i"
              @update:model-value="limit(exit, $event)" />
          </label>
          <label v-if="exit.rounds && !single" class="vr-form-field">
            <span>{{ t('factory.flow.exhausted') }}</span>
            <VSelect :model-value="exit['x-berth']?.on_exhausted" :options="states.filter(id => id !== stage.state && id !== exit.to)" :placeholder="t('factory.inspector.ask')" show-clear
              :data-testid="'factory-exhausted-' + i" @update:model-value="exit['x-berth'] = { ...exit['x-berth'], on_exhausted: $event || undefined }" />
          </label>
        </template>
        <VButton text severity="secondary" size="small" :label="t(exit.when ? 'factory.inspector.clearCondition' : 'factory.inspector.addCondition')"
          @click="exit.when = exit.when ? undefined : { field: 'status', in: [] }" />
        <BlueprintCondition v-if="exit.when" :condition="exit.when" :stages="stages" :current="stage.id" :reports="reports" :library="library" />
        <label class="vr-form-field">
          <span>{{ t('factory.inspector.post') }}</span>
          <VInputText :model-value="exit.post" @update:model-value="exit.post = $event || undefined" />
        </label>
        <small v-if="!exit.when && i < stage.exits.length - 1" role="alert">{{ t('factory.inspector.unreachable') }}</small>
      </div>
    </details>
  </div>
  <VButton v-if="deleted" size="small" text :label="t('factory.inspector.restoreExit')"
    @click="stage.exits.splice(deleted.index, 0, deleted.exit); deleted = undefined" />
</template>

<style scoped>
.reviewer { border: 1px solid var(--vr-color-border); padding: var(--vr-space-2); border-radius: var(--vr-radius-md); }
.row { display: flex; align-items: center; flex-wrap: wrap; gap: var(--vr-space-1); }
.row > :first-child { flex: 1; min-width: 7em; }
details { border-block-start: 1px solid var(--vr-color-border); }
summary { cursor: pointer; padding: var(--vr-space-2) 0; overflow-wrap: anywhere; }
.selected > summary { color: var(--vr-color-accent); }
.fields { display: grid; grid-template-columns: minmax(0, 1fr); gap: var(--vr-space-2); padding-bottom: var(--vr-space-3); }
small { color: var(--vr-color-text-muted); }
</style>
