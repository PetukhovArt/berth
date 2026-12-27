<script setup lang="ts">
import { computed, nextTick, ref, shallowRef, watch } from 'vue';
import { LaunchModelEffortPicker } from '../../../entities/session';
import { ROUTE_KINDS } from '../../../features/edit-router';
import { t } from '../../../shared/lib/i18n/i18n';
import { ArrowDown, ArrowUp, Trash2 } from '../../../shared/ui/icons';
import { VButton, VIconButton, VInputText, VMultiSelect, VSelect, VTextarea } from '../../../shared/ui/kit';
import { runnerInputs, type Exit, type Stage } from '../model/blueprint';
import BlueprintCondition from './BlueprintCondition.vue';

const props = defineProps<{ stage: Stage; stages: string[]; states: string[]; exitIndex?: number | null; single: boolean }>();
const entries = ref<HTMLElement>();
const keys = new WeakMap<Exit, symbol>();
function exitKey(exit: Exit) {
  const key = keys.get(exit) ?? Symbol();
  keys.set(exit, key);
  return key;
}

const deleted = shallowRef<{ index: number; exit: Exit }>();
const agent = computed(() => props.stage['x-berth']?.agent);
const harnesses = computed(() => [
  { label: t('factory.inspector.inherit'), value: '' },
  ...ROUTE_KINDS.map(value => ({ label: value, value })),
]);
const actions = computed(() => [
  ...(props.stage.state ? [{ label: t('factory.inspector.move'), value: 'to' }] : []),
  { label: t('factory.inspector.ask'), value: 'ask' },
  { label: t('factory.inspector.stay'), value: 'stay' },
]);

function setAgent(harness: string) {
  const hints = props.stage['x-berth'] ?? {};
  if (harness) hints.agent = { harness };
  else delete hints.agent;
  props.stage['x-berth'] = Object.keys(hints).length ? hints : undefined;
}

function setAction(exit: Exit, action: 'to' | 'ask' | 'stay') {
  delete exit.to;
  delete exit.ask;
  delete exit.stay;
  if (action === 'to') exit.to = props.states.find(id => id !== props.stage.state) ?? '';
  else {
    delete exit.rounds;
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
watch(() => props.exitIndex, reveal, { immediate: true });

function addExit() {
  const exits = props.stage.exits;
  const fallback = exits.findIndex(exit => !exit.when);
  const index = fallback < 0 ? exits.length : fallback;
  const exit: Exit = { ask: true };
  if (fallback >= 0) exit.when = { field: 'status', in: [''] };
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
  <template v-if="single">
    <label class="vr-form-field">
      <span>{{ t('factory.inspector.agent') }}</span>
      <VSelect :model-value="agent?.harness ?? ''" :options="harnesses" option-label="label" option-value="value"
        :aria-label="t('factory.inspector.agent')" :placeholder="t('factory.inspector.inherit')" data-testid="factory-stage-harness" @update:model-value="setAgent" />
    </label>
    <template v-if="agent">
      <LaunchModelEffortPicker :harness="agent.harness" :model="agent.model" :effort="agent.effort"
        trigger-testid="factory-stage-agent-pair" @change="Object.assign(agent, $event)" />
      <small>{{ t('factory.inspector.agentHint') }}</small>
    </template>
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
            <VSelect v-model="exit.to" :options="states" :aria-label="t('factory.inspector.target')" :data-testid="'factory-exit-to-' + i" />
          </label>
          <label class="vr-form-field">
            <span>{{ t('factory.inspector.rounds') }}</span>
            <VInputText :model-value="exit.rounds?.toString()" type="number" min="1" max="4294967295" step="1"
              :placeholder="t('factory.inspector.unlimited')" :data-testid="'factory-exit-rounds-' + i"
              @update:model-value="exit.rounds = $event ? Number($event) : undefined" />
          </label>
        </template>
        <VButton text severity="secondary" size="small" :label="t(exit.when ? 'factory.inspector.clearCondition' : 'factory.inspector.addCondition')"
          @click="exit.when = exit.when ? undefined : { field: 'status', in: [''] }" />
        <BlueprintCondition v-if="exit.when" :condition="exit.when" :stages="stages" :current="stage.id" />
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
.row { display: flex; align-items: center; flex-wrap: wrap; gap: var(--vr-space-1); }
.row > :first-child { flex: 1; min-width: 7em; }
details { border-block-start: 1px solid var(--vr-color-border); }
summary { cursor: pointer; padding: var(--vr-space-2) 0; overflow-wrap: anywhere; }
.selected > summary { color: var(--vr-color-accent); }
.fields { display: grid; grid-template-columns: minmax(0, 1fr); gap: var(--vr-space-2); padding-bottom: var(--vr-space-3); }
small { color: var(--vr-color-text-muted); }
</style>
