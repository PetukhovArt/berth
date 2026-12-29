<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { VButton, VMessage, VSelect } from '../../../shared/ui/kit';
import { reportOptions } from '../model/blueprintReports';
import { teamGate } from '../model/blueprintGraph';
import type { Blueprint, Stage, When } from '../model/blueprint';

const props = defineProps<{ blueprint: Blueprint; library: Stage[]; start: string; teamReview?: boolean }>();
const emit = defineEmits<{ visit: [id: string] }>();
const trace = ref<string[]>([]);
const reports = ref<Record<string, Record<string, string>>>({});
const choice = ref<Record<string, string>>({});
const waiting = ref('');
const id = computed(() => trace.value.at(-1) ?? props.start);
const stage = computed(() => props.blueprint.stages.find(s => s.state === id.value));
const gate = computed(() => props.blueprint.gates.find(g => g.state === id.value));
const perStage = computed(() => props.blueprint.session === 'per-stage');
const canSkip = computed(() => perStage.value && props.blueprint['x-berth']?.allow_skip);
const collector = computed(() => perStage.value && stage.value?.['x-berth']?.reviewers ? stage.value['x-collector'] : undefined);
const panel = computed(() => collector.value && stage.value?.['x-berth']?.reviewers);
const verdicts = ref<string[]>([]);
const fields = computed(() => {
  const active = stage.value;
  const values = new Map<string, Set<string>>();
  if (!active) return values;
  const fields = reportOptions(active, props.library, props.blueprint.stages);
  function collect(condition?: When, source?: string) {
    if (!condition || (condition.stage ?? source) !== active?.id) return;
    if (collector.value && ['status', collector.value.field].includes(condition.field)) return;
    const options = values.get(condition.field) ?? fields.get(condition.field) ?? new Set<string>();
    for (const value of condition.in) if (value) options.add(value);
    values.set(condition.field, options);
  }
  for (const item of props.blueprint.stages) for (const exit of item.exits) collect(exit.when, item.id);
  for (const item of props.blueprint.gates) {
    if (!teamState(item.state)) collect(item.when ?? (canSkip.value ? item.skip : undefined), item.shows.at(-1));
  }
  return values;
});
function report() {
  const result = { ...choice.value };
  if (collector.value) {
    result.status = ['blocked', 'question', 'issues'].find(v => verdicts.value.includes(v)) ?? 'done';
    const { field, pass, revise } = collector.value;
    result[field] = result.status !== 'done' || verdicts.value.includes(revise) ? revise : pass;
  }
  return result;
}
function matches(when: When, source?: string) {
  const key = when.stage ?? source;
  const data = key === stage.value?.id ? report() : key && reports.value[key];
  const value = data && data[when.field];
  return !!value && when.in.includes(value);
}
function teamState(id: string) {
  return teamGate(props.blueprint, id, props.teamReview);
}
const teamMerges = computed(() => teamState(id.value) && props.blueprint.gates.some(g => g.approve === id.value && teamState(g.state)));
const merged = computed(() => props.blueprint.events.find(e => e.on === 'mr.merged' && (!e.in || e.in.includes(id.value)))?.to);
const autoApprove = computed(() => {
  const g = gate.value;
  if (!g || teamState(g.state)) return false;
  const source = g.shows.at(-1);
  if (g.when) return !matches(g.when, source);
  return canSkip.value && !!g.skip && matches(g.skip, source);
});
const exit = computed(() => stage.value?.exits.find(e => !e.when || matches(e.when, stage.value?.id)));
const moves = computed(() => trace.value.filter((from, i) => from === id.value && trace.value[i + 1] === exit.value?.to).length);
const capped = computed(() => !!exit.value?.rounds && moves.value >= exit.value.rounds);
const onExhausted = computed(() => perStage.value ? exit.value?.['x-berth']?.on_exhausted : undefined);
const destination = computed(() => capped.value ? onExhausted.value : exit.value?.to);
function visit(target: string) {
  trace.value.push(target);
  waiting.value = '';
  choice.value = {};
  verdicts.value = panel.value?.map(() => collector.value?.pass ?? '') ?? [];
  emit('visit', target);
}
function advance() {
  if (!stage.value || !exit.value) return;
  reports.value[stage.value.id] = report();
  if (destination.value) visit(destination.value);
  else waiting.value = t(exit.value.stay ? 'factory.inspector.stay' : 'factory.inspector.ask');
}
function reset() {
  reports.value = {};
  trace.value = [];
  visit(props.start);
}
watch(() => props.start, reset, { immediate: true });
</script>

<template>
  <div class="simulation" data-testid="factory-simulation">
    <small>{{ t('factory.flow.dry') }}</small>
    <template v-if="waiting">
      <VMessage severity="info">{{ waiting }}</VMessage>
      <VButton :label="t('factory.flow.retry')" @click="waiting = ''" />
    </template>
    <template v-else-if="stage">
      <strong>{{ stage.role }}</strong>
      <template v-if="collector">
      <label v-for="(reviewer, i) in panel" :key="i" class="vr-form-field">
        <span>{{ reviewer.harness }} · {{ reviewer.role }}</span>
        <VSelect v-model="verdicts[i]" :options="[collector.pass, collector.revise, 'blocked', 'question', 'issues']" :data-testid="'factory-sim-review-' + i" />
      </label>
      <small v-if="panel">Collector · {{ report().status }} · {{ report()[collector.field] }}</small>
      </template>
      <label v-for="[field, options] in fields" :key="field" class="vr-form-field">
        <span>{{ field }}</span>
        <VSelect v-model="choice[field]" :options="[...options]" show-clear :placeholder="t('factory.flow.other')" :data-testid="'factory-sim-' + field" />
      </label>
      <small v-if="exit?.rounds">{{ t('factory.flow.moved') }} {{ moves }} / {{ exit.rounds }}</small>
      <VMessage v-if="capped" severity="warn">{{ t('factory.flow.exhausted') }} · {{ destination ?? t('factory.inspector.ask') }}</VMessage>
      <VButton :disabled="!exit" :label="destination ? '→ ' + destination : t(!exit ? 'factory.flow.noMatch' : exit.stay ? 'factory.inspector.stay' : 'factory.inspector.ask')" data-testid="factory-sim-next" @click="advance" />
    </template>
    <template v-else-if="gate && !autoApprove && teamMerges">
      <VMessage severity="info">{{ t('factory.flow.teamMerges') }}</VMessage>
      <VButton v-if="merged" :label="'mr.merged → ' + merged" data-testid="factory-sim-merged" @click="visit(merged)" />
    </template>
    <template v-else-if="gate">
      <VButton :label="t(autoApprove ? 'factory.flow.skip' : 'factory.editor.approve') + ' → ' + gate.approve" data-testid="factory-sim-approve" @click="visit(gate.approve)" />
      <VButton v-if="!autoApprove" severity="secondary" :label="t('factory.editor.reject') + ' → ' + gate.reject" data-testid="factory-sim-reject" @click="visit(gate.reject)" />
    </template>
    <strong v-else>{{ t('factory.editor.end') }}</strong>
    <VButton severity="secondary" text :label="t('factory.flow.restart')" data-testid="factory-sim-reset" @click="reset" />
    <small>{{ trace.join(' → ') }}</small>
  </div>
</template>

<style scoped>
.simulation { display: grid; grid-template-columns: minmax(0, 1fr); gap: var(--vr-space-3); overflow-wrap: anywhere; }
small { color: var(--vr-color-text-muted); }
</style>
