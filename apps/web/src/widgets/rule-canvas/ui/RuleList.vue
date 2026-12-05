<script setup lang="ts">
import { ruleBadge, stepAt, stepsOf, stoppedAt, triggerOf, type RuleGroup, type RuleRun, type RuleStep, type ShownRule } from '../../../entities/rule';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { ChevronRight, Layers, UserRound, Zap } from '../../../shared/ui/icons';
import { VRowButton } from '../../../shared/ui/kit';
import { STATE_COLOR, STATE_ICON } from '../lib/look';
import RuleStatus from './RuleStatus.vue';

const props = defineProps<{ groups: RuleGroup[]; selected: string | null; live: ReadonlyMap<string, RuleRun> }>();
const emit = defineEmits<{ open: [key: string] }>();
const { t } = useI18n();

function liveStep(rule: ShownRule): string | null {
  const run = props.live.get(rule.key);
  const at = run ? stoppedAt(run) : null;
  const step = at ? stepAt(rule.ast, at) : null;
  return step ? [step.kind, step.detail].filter(Boolean).join(' · ') : null;
}

function chips(rule: ShownRule): string[] {
  const of = (steps: RuleStep[]): string[] =>
    steps.flatMap((step) => {
      if (step.kind !== 'if') return [step.kind];
      const arm = (name: string, inner: RuleStep[]) => (inner.length ? [`${name}: ${inner.map((each) => each.kind).join(', ')}`] : []);
      return ['if', ...arm('then', step.thenSteps), ...arm('else', step.elseSteps)];
    });
  return of(stepsOf(rule.ast));
}
</script>

<template>
  <div class="list" data-testid="rule-list">
    <section v-for="group in groups" :key="group.id" class="group" :data-group="group.id" data-testid="rule-list-group">
      <header class="head">
        <component :is="group.personal ? UserRound : Layers" :size="13" class="muted" />
        <span class="title">{{ group.personal ? t('rules.personal') : group.title }}</span>
        <span v-if="group.personal" class="note">{{ t('rules.onlyYou') }}</span>
        <span v-for="project in group.projects" v-else :key="project" class="chip">{{ project }}</span>
      </header>
      <VRowButton
        v-for="rule in group.rules"
        :key="rule.key"
        class="row"
        align="start"
        :active="selected === rule.key"
        :aria-label="t('rules.open', { name: rule.name })"
        data-testid="rule-list-row"
        :data-rule="rule.key"
        @click="emit('open', rule.key)"
      >
        <span class="row-body">
          <span class="row-head">
            <span class="name">{{ rule.name }}</span>
            <RuleStatus :badge="ruleBadge(rule)" />
            <span v-if="live.has(rule.key)" class="live" data-testid="rule-list-live"><span class="dot" />{{ t('rules.live.lane') }}</span>
            <ChevronRight :size="12" class="subtle" />
          </span>
          <span v-if="live.has(rule.key) && liveStep(rule)" class="steps">
            <span class="step current" :style="{ '--state': STATE_COLOR.waiting }" data-testid="rule-list-live-step"><component :is="STATE_ICON.waiting" :size="11" class="state-icon" />{{ liveStep(rule) }}</span>
          </span>
          <span v-else class="steps">
            <span class="step trigger"><Zap :size="11" class="muted" />{{ triggerOf(rule.ast).on }}</span>
            <template v-for="(chip, index) in chips(rule)" :key="index">
              <ChevronRight :size="10" class="subtle" />
              <span class="step">{{ chip }}</span>
            </template>
          </span>
        </span>
      </VRowButton>
    </section>
  </div>
</template>

<style scoped>
.list {
  display: flex;
  flex-direction: column;
}

.head {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
  padding: var(--vr-space-3) var(--vr-space-4) 6px;
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
}

.title {
  color: var(--vr-color-text);
  font-size: var(--vr-font-size-label);
  font-weight: 600;
}

.note,
.subtle {
  flex: none;
  color: var(--vr-color-text-subtle);
}

.muted {
  flex: none;
  color: var(--vr-color-text-muted);
}

.chip {
  display: inline-flex;
  align-items: center;
  height: 20px;
  padding: 0 7px;
  border-radius: var(--vr-radius-chip);
  background: var(--vr-color-chip-bg);
  font-size: var(--vr-font-size-note);
}

.row {
  min-height: var(--vr-size-touch);
  padding: 10px var(--vr-space-4);
  border-top: 1px solid var(--vr-color-border);
  border-radius: 0;
}

.row-body {
  display: flex;
  flex-direction: column;
  gap: 6px;
  min-width: 0;
  white-space: normal;
}

.row-head {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
}

.name {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.steps {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-1);
}

.step {
  display: inline-flex;
  align-items: center;
  gap: var(--vr-space-1);
  height: 22px;
  padding: 0 7px;
  border: 1px solid transparent;
  border-radius: var(--vr-radius-md);
  background: var(--vr-color-surface-muted);
  font-size: var(--vr-font-size-note);
  white-space: nowrap;
}

.step.current {
  border-color: var(--state);
  font-family: var(--vr-font-mono);
}

.state-icon {
  flex: none;
  color: var(--state);
}

.live {
  display: inline-flex;
  flex: none;
  align-items: center;
  gap: 4px;
  height: 20px;
  padding: 0 7px;
  border-radius: var(--vr-radius-chip);
  background: var(--vr-tint-running);
  color: var(--vr-status-running);
  font-size: var(--vr-font-size-note);
  white-space: nowrap;
}

.dot {
  width: 6px;
  height: 6px;
  border-radius: var(--vr-radius-full);
  background: currentcolor;
}

.step.trigger {
  border-color: var(--vr-color-border-strong);
  background: var(--vr-color-chip-bg);
  font-family: var(--vr-font-mono);
}
</style>
