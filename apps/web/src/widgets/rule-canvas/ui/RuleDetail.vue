<script setup lang="ts">
import { computed } from 'vue';
import { freshSkip, isPaintable, ruleStatus, runTone, shortVersion, stepsOf, stoppedAt, triggerOf, turnedOff, TRIGGER_PATH, type RuleRun, type RuleStep, type ShownRule, type StepState } from '../../../entities/rule';
import { copyText } from '../../../shared/lib/atlassian';
import { highlightLines } from '../../../shared/lib/content/highlight';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { Copy, SkipForward, X } from '../../../shared/ui/icons';
import { VButton, VMessage, VRowButton, vTooltip } from '../../../shared/ui/kit';
import { RUN_COLOR, runStatusKey, STATE_COLOR, STATE_ICON } from '../lib/look';
import { useWhen } from '../lib/when';
import RuleStatus from './RuleStatus.vue';

const props = defineProps<{ rule: ShownRule; owner: string; run: string | null; followed?: string | null; steps?: boolean; runsOnly?: boolean; note?: string | null }>();
const emit = defineEmits<{ close: []; pick: [run: string | null] }>();
const { t, formatDate } = useI18n();
const when = useWhen();

const lines = computed(() => highlightLines(props.rule.yaml.trimEnd(), 'rule.yaml'));
const runs = computed(() => props.rule.runs);
const picked = computed(() => runs.value.find((run) => run.id === props.run) ?? null);
const painted = computed(() => picked.value ?? runs.value.find((run) => run.id === props.followed) ?? null);
const hasOld = computed(() => runs.value.some((run) => !isPaintable(props.rule, run)));
const off = computed(() => turnedOff(props.rule));
const waiting = computed(() => props.rule.waiting);
const skip = computed(() => props.rule.last_skip);
const skipFirst = computed(() => freshSkip(props.rule) !== null);

function runLabel(run: RuleRun): string {
  const status = runStatusKey(run.status);
  return status ? t(`rules.runStatus.${status}`) : run.status;
}

type Labelled = { path: string; label: string };
function flatten(steps: RuleStep[], arm: string): Labelled[] {
  return steps.flatMap((step) => [{ path: step.path, label: arm ? `${arm}: ${step.kind}` : step.kind }, ...flatten(step.thenSteps, 'then'), ...flatten(step.elseSteps, 'else')]);
}
const labelled = computed<Labelled[]>(() => [{ path: TRIGGER_PATH, label: triggerOf(props.rule.ast).on }, ...flatten(stepsOf(props.rule.ast), '')]);
const stepName = (path: string) => labelled.value.find((step) => step.path === path)?.label ?? path;

function why(run: RuleRun): string {
  if (run.reason) return run.reason;
  const at = stoppedAt(run);
  if (at) return t('rules.detail.stoppedAt', { step: stepName(at) });
  return run.event?.kind ?? '';
}

const stepStates = computed(() => {
  const run = painted.value;
  if (!run || !isPaintable(props.rule, run)) return [];
  const states = new Map<string, StepState>(run.steps.map((step) => [step.path, step.state]));
  states.set(TRIGGER_PATH, 'done');
  return labelled.value.flatMap((step) => {
    const state = states.get(step.path);
    return state ? [{ ...step, state }] : [];
  });
});

function pick(run: RuleRun) {
  if (!isPaintable(props.rule, run)) return;
  emit('pick', props.run === run.id ? null : run.id);
}
</script>

<template>
  <section class="detail" data-testid="rule-detail">
    <header v-if="!runsOnly" class="head">
      <div class="title-row">
        <h2 class="name">{{ rule.name }}</h2>
        <VButton v-tooltip="t('rules.detail.close')" text severity="secondary" size="small" :aria-label="t('rules.detail.close')" data-testid="rule-detail-close" @click="emit('close')">
          <template #icon><X :size="14" /></template>
        </VButton>
      </div>
      <div class="meta">
        <RuleStatus :badge="ruleStatus(rule)" />
        <span class="mono">{{ rule.scope }}</span>
        <span>{{ t('rules.detail.owner', { owner }) }} · {{ t('rules.detail.version', { version: shortVersion(rule.version) }) }} · {{ t('rules.detail.updated', { date: formatDate(rule.updated_at, { dateStyle: 'medium' }) }) }}</span>
        <span v-if="rule.next_run_at !== null" data-testid="rule-next-run">{{ t('rules.nextRun', { time: when(rule.next_run_at) }) }}</span>
      </div>
      <VMessage v-if="off?.by === 'person'" severity="secondary" size="small" data-testid="rule-off">{{ t('rules.detail.offByPerson', { name: off.name }) }}</VMessage>
      <VMessage v-else-if="off?.by === 'hub'" severity="error" size="small" data-testid="rule-off">{{ t('rules.detail.offByHub', { reason: off.reason }) }}</VMessage>
      <VMessage v-if="waiting" severity="warn" size="small" data-testid="rule-waiting">
        {{ t(rule.status === 'live' ? 'rules.detail.waitingOverLive' : 'rules.detail.waitingNew', { agent: waiting.agent, version: shortVersion(waiting.version), time: when(waiting.created_at) }) }}
      </VMessage>
      <p v-if="note" class="subtle" data-testid="rule-edit-note">{{ note }}</p>
    </header>
    <div class="body">
      <div v-if="!runsOnly" class="section-head">
        <h3>{{ t('rules.detail.yaml') }}</h3>
        <VButton severity="secondary" size="small" :label="t('rules.detail.copy')" data-testid="rule-yaml-copy" @click="copyText(rule.yaml)">
          <template #icon><Copy :size="13" /></template>
        </VButton>
      </div>
      <pre v-if="!runsOnly" class="yaml" data-testid="rule-yaml"><code><span v-for="(line, index) in lines" :key="index" class="line"><span class="number">{{ index + 1 }}</span><span v-html="line" /></span></code></pre>
      <div class="section-head">
        <h3>{{ t('rules.detail.lastRuns', { count: runs.length }) }}</h3>
        <span v-if="runs.length" class="subtle">{{ t('rules.detail.newestFirst') }}</span>
      </div>
      <p v-if="!runs.length && !skipFirst" class="subtle">{{ t('rules.detail.noRuns') }}</p>
      <div v-else class="runs" data-testid="rule-runs">
        <div v-if="skip && skipFirst" class="run skip-row" data-testid="rule-skip">
          <span class="run-line">
            <span class="time">{{ when(skip.at) }}</span>
            <span class="run-status skipped"><SkipForward :size="11" />{{ t('rules.skip.label') }}</span>
            <span v-tooltip="skip.reason" class="why">{{ skip.reason }}</span>
          </span>
        </div>
        <VRowButton
          v-for="item in runs"
          :key="item.id"
          v-tooltip="isPaintable(rule, item) ? t('rules.detail.paintRun') : t('rules.detail.oldRun', { version: shortVersion(item.version), current: shortVersion(rule.version) })"
          class="run"
          :active="run === item.id"
          :aria-pressed="run === item.id"
          :aria-disabled="!isPaintable(rule, item) || undefined"
          :data-status="item.status"
          data-testid="rule-run"
          @click="pick(item)"
        >
          <span class="run-line">
            <span class="time">{{ when(item.created_at) }}</span>
            <span class="run-status" :style="{ color: RUN_COLOR[runTone(item)] }"><span class="dot" />{{ runLabel(item) }}</span>
            <span class="why">{{ why(item) }}</span>
            <span class="version">{{ shortVersion(item.version) }}</span>
          </span>
        </VRowButton>
      </div>
      <p v-if="skip && !skipFirst" class="subtle" data-testid="rule-skip">{{ t('rules.skip.older', { time: when(skip.at), reason: skip.reason }) }}</p>
      <p v-if="runs.length" class="subtle">{{ hasOld ? t('rules.detail.oldHint') : t('rules.detail.pickHint') }}</p>
      <template v-if="steps && painted && stepStates.length">
        <h3>{{ t(picked ? 'rules.detail.stepsIn' : 'rules.live.stepsIn', { time: when(painted.created_at) }) }}</h3>
        <div class="chips" data-testid="rule-run-steps">
          <span v-for="step in stepStates" :key="step.path" class="state-chip" :data-state="step.state" v-tooltip="`${step.label}: ${t(`rules.state.${step.state}`)}`" :style="{ '--state': STATE_COLOR[step.state] }">
            <component :is="STATE_ICON[step.state]" :size="12" :stroke-width="2.2" class="state-icon" />{{ step.label }}
          </span>
        </div>
      </template>
    </div>
  </section>
</template>

<style scoped>
.detail {
  display: flex;
  flex-direction: column;
  min-height: 0;
  background: var(--vr-color-surface);
}

.head {
  display: flex;
  flex: none;
  flex-direction: column;
  gap: 6px;
  padding: 10px 8px 10px var(--vr-space-4);
  border-bottom: 1px solid var(--vr-color-border);
}

.title-row {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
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

.mono {
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-note);
}

.body {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: var(--vr-space-2);
  min-height: 0;
  overflow: auto;
  padding: var(--vr-space-3) var(--vr-space-4) var(--vr-space-4);
}

.section-head {
  display: flex;
  align-items: baseline;
  gap: var(--vr-space-2);
  margin-top: 6px;
}

.section-head:first-child {
  margin-top: 0;
}

h3 {
  flex: 1;
  margin: 0;
  font-size: var(--vr-font-size-label);
  font-weight: 600;
}

.subtle {
  margin: 0;
  color: var(--vr-color-text-subtle);
  font-size: var(--vr-font-size-xs);
  line-height: 1.4;
}

.yaml {
  flex: none;
  max-height: 14rem;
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

.runs {
  display: flex;
  flex: none;
  flex-direction: column;
  overflow: hidden;
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-lg);
}

.run {
  padding: 6px 10px;
  border-top: 1px solid var(--vr-color-border);
  border-radius: 0;
  font-size: var(--vr-font-size-control);
}

.run:first-child {
  border-top: 0;
}

.run[aria-disabled='true'] {
  opacity: 0.6;
  cursor: default;
}

.skip-row {
  display: flex;
  align-items: center;
}

.skipped {
  color: var(--vr-status-idle);
}

.run-line {
  display: flex;
  flex: 1;
  align-items: center;
  gap: 10px;
  min-width: 0;
}

.time {
  flex: none;
  width: 7.5em;
  color: var(--vr-color-text-muted);
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-note);
  white-space: nowrap;
}

.run-status {
  display: inline-flex;
  flex: none;
  align-items: center;
  gap: 5px;
  width: 6em;
  white-space: nowrap;
}

.dot {
  width: 6px;
  height: 6px;
  border-radius: var(--vr-radius-full);
  background: currentcolor;
}

.why {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  color: var(--vr-color-text-muted);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.version {
  flex: none;
  color: var(--vr-color-text-subtle);
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-2xs);
}

:root[data-vr-viewport='phone'] .run-line {
  flex-wrap: wrap;
  row-gap: 2px;
}

:root[data-vr-viewport='phone'] .run {
  min-height: var(--vr-size-touch);
}

:root[data-vr-viewport='phone'] .why {
  flex-basis: 100%;
  order: 4;
}

.chips {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.state-chip {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 24px;
  padding: 0 7px;
  border: 1px solid var(--state);
  border-radius: var(--vr-radius-md);
  font-size: var(--vr-font-size-note);
  white-space: nowrap;
}

.state-chip[data-state='skipped'],
.state-chip[data-state='not_reached'],
.state-chip[data-state='pending'] {
  border-style: dashed;
}

.state-chip[data-state='not_reached'],
.state-chip[data-state='pending'] {
  opacity: 0.6;
}

.state-icon {
  color: var(--state);
}
</style>
