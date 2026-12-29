<script setup lang="ts">
import { computed, shallowRef } from 'vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { VButton, VMultiSelect, VSelect, VTextarea } from '../../../shared/ui/kit';
import { eventNames, type Blueprint, type BlueprintEvent, type Gate } from '../model/blueprint';
import BlueprintCondition from './BlueprintCondition.vue';
import BlueprintStage from './BlueprintStage.vue';

const props = defineProps<{ blueprint: Blueprint; library: Blueprint['stages']; stateId: string | null; exitIndex?: number | null }>();
const states = computed(() => props.blueprint.states.map(item => item.id));
const stages = computed(() => props.blueprint.stages.map(item => item.id));
const state = computed(() => props.blueprint.states.find(item => item.id === props.stateId));
const gate = computed(() => props.blueprint.gates.find(item => item.state === props.stateId));
const stage = computed(() => props.blueprint.stages.find(item => item.state === props.stateId));
const selected = shallowRef<BlueprintEvent>();
const deleted = shallowRef<{ index: number; event: BlueprintEvent }>();
const event = computed(() => props.blueprint.events.find(item => item === selected.value) ?? props.blueprint.events[0]);
const scopedEvents = ['ticket.edited', 'mr.returned', 'mr.merged'];
const eventStage = computed(() => props.blueprint.stages.find(item => !item.state && item.id === event.value?.stage));
const activeStage = computed(() => props.stateId === null ? eventStage.value : stage.value);
const gateCondition = computed(() => gate.value?.when ?? gate.value?.skip);
const eventOptions = computed(() => props.blueprint.events.map((item, index) => ({
  label: (index + 1) + '. ' + item.on + ' → ' + (item.to ?? item.stage ?? t('factory.inspector.ask')), value: index,
})));
const gateOptions = computed(() => [
  { label: t('factory.inspector.always'), value: 'always' },
  { label: t('factory.inspector.when'), value: 'when' },
  { label: t('factory.inspector.skip'), value: 'skip' },
]);
const editOptions = computed(() => [
  { label: t('factory.inspector.move'), value: 'to' },
  { label: t('factory.inspector.ask'), value: 'ask' },
]);

function gateMode(item: Gate, mode: 'always' | 'when' | 'skip') {
  const condition = item.when ?? item.skip ?? { field: 'status', in: [''] };
  delete item.skip;
  delete item.when;
  if (mode === 'always') return;
  condition.stage ??= item.shows.at(-1) ?? stages.value[0];
  item[mode] = condition;
}

function changeEvent(item: BlueprintEvent, on: string, ask = false) {
  item.on = on;
  delete item.stage;
  delete item.ask;
  delete item.to;
  if (!scopedEvents.includes(on)) delete item.in;
  if (on === 'mr.review_requested' || on === 'mr.returned') {
    item.stage = props.blueprint.stages.find(s => !s.state)?.id ?? stages.value[0];
  } else if (ask) item.ask = '';
  else item.to = props.blueprint.states.find(s => s.kind === (on === 'ticket.closed' || on === 'mr.merged' ? 'end' : 'work'))?.id;
}

function addEvent() {
  const events = props.blueprint.events;
  const item = { on: 'ticket.edited' };
  changeEvent(item, item.on);
  events.push(item);
  selected.value = events.at(-1);
}

function removeEvent(item: BlueprintEvent) {
  const index = props.blueprint.events.indexOf(item);
  deleted.value = { index, event: item };
  props.blueprint.events.splice(index, 1);
}
</script>

<template>
  <div class="inspector" data-testid="factory-inspector">
    <label v-if="state" class="vr-form-field">
      <span>{{ t('factory.inspector.description') }}</span>
      <VTextarea v-model="state.description" rows="3" data-testid="factory-state-description" />
    </label>
    <template v-if="gate">
      <label class="vr-form-field">
        <span>{{ t('factory.inspector.shows') }}</span>
        <VMultiSelect v-model="gate.shows" :options="stages" :aria-label="t('factory.inspector.shows')" filter />
      </label>
      <label v-for="decision in (['approve', 'reject'] as const)" :key="decision" class="vr-form-field">
        <span>{{ t(`factory.inspector.${decision}`) }}</span>
        <VSelect v-model="gate[decision]" :options="states" :aria-label="t(`factory.inspector.${decision}`)" :data-testid="'factory-gate-' + decision" />
      </label>
      <label class="vr-form-field">
        <span>{{ t('factory.inspector.gate') }}</span>
        <VSelect :model-value="gate.when ? 'when' : gate.skip ? 'skip' : 'always'" :aria-label="t('factory.inspector.gate')"
          :options="gateOptions" option-label="label" option-value="value" @update:model-value="gateMode(gate, $event)" />
      </label>
      <BlueprintCondition v-if="gateCondition" :condition="gateCondition" :stages="stages" :reports="blueprint.stages" :library="library" />
    </template>
    <template v-if="stateId === null">
      <VSelect :model-value="event && blueprint.events.indexOf(event)" :options="eventOptions" option-label="label" option-value="value"
        :aria-label="t('factory.inspector.event')" data-testid="factory-select-event" @update:model-value="selected = blueprint.events[$event]" />
      <div class="row">
        <VButton size="small" text :label="t('factory.inspector.addEvent')" data-testid="factory-add-event" @click="addEvent" />
        <VButton v-if="event" size="small" text severity="danger" :label="t('factory.control.remove')" @click="removeEvent(event)" />
        <VButton v-if="deleted" size="small" text :label="t('factory.inspector.restoreEvent')"
          @click="blueprint.events.splice(deleted.index, 0, deleted.event); selected = deleted.event; deleted = undefined" />
      </div>
      <template v-if="event">
        <label class="vr-form-field">
          <span>{{ t('factory.inspector.event') }}</span>
          <VSelect :model-value="event.on" :options="eventNames" :aria-label="t('factory.inspector.event')" @update:model-value="changeEvent(event, $event)" />
        </label>
        <label v-if="event.in || scopedEvents.includes(event.on) || (blueprint.session === 'per-stage' && event.on !== 'ticket.taken')" class="vr-form-field">
          <span>{{ t('factory.inspector.from') }}</span>
          <VMultiSelect :model-value="event.in" :options="states" :aria-label="t('factory.inspector.from')" filter
            data-testid="factory-event-from" :placeholder="t('factory.inspector.all')" @update:model-value="event.in = $event?.length ? $event : undefined" />
          <small v-if="blueprint.session !== 'per-stage'">{{ t('factory.inspector.fromHint') }}</small>
        </label>
        <VSelect v-if="event.on === 'ticket.edited'" :model-value="event.ask === undefined ? 'to' : 'ask'" :options="editOptions"
          :aria-label="t('factory.inspector.action')" option-label="label" option-value="value" @update:model-value="changeEvent(event, event.on, $event === 'ask')" />
        <label v-if="event.stage !== undefined" class="vr-form-field">
          <span>{{ t('factory.preview.step') }}</span>
          <VSelect v-model="event.stage" :options="stages" :aria-label="t('factory.preview.step')" />
        </label>
        <label v-else-if="event.ask !== undefined" class="vr-form-field">
          <span>{{ t('factory.inspector.ask') }}</span>
          <VTextarea v-model="event.ask" rows="3" required />
        </label>
        <label v-else class="vr-form-field">
          <span>{{ t('factory.inspector.target') }}</span>
          <VSelect v-model="event.to" :options="states" :aria-label="t('factory.inspector.target')" data-testid="factory-event-target" />
        </label>
      </template>
    </template>
    <BlueprintStage v-if="activeStage" :key="activeStage.id"
      :reports="blueprint.stages" :library="library"
      :stage="activeStage" :stages="stages" :states="states" :exit-index="exitIndex" :single="blueprint.session !== 'per-stage'" />
  </div>
</template>

<style scoped>
.inspector { display: grid; grid-template-columns: minmax(0, 1fr); gap: var(--vr-space-3); font-size: var(--vr-font-size-sm); overflow-wrap: anywhere; }
.inspector :deep(.vr-form-field > :is(input, textarea, .p-select, .p-multiselect)) { min-width: 0; width: 100%; box-sizing: border-box; }
.row { display: flex; flex-wrap: wrap; gap: var(--vr-space-1); }
</style>
