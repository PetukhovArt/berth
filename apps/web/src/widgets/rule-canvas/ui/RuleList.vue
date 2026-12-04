<script setup lang="ts">
import { stepsOf, triggerOf, type RuleGroup, type RuleStep, type ShownRule } from '../../../entities/rule';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { ChevronRight, Layers, UserRound, Zap } from '../../../shared/ui/icons';
import { VRowButton } from '../../../shared/ui/kit';
import { BADGED_STATUS } from '../lib/look';
import RuleStatus from './RuleStatus.vue';

defineProps<{ groups: RuleGroup[]; selected: string | null }>();
const emit = defineEmits<{ open: [key: string] }>();
const { t } = useI18n();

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
            <RuleStatus v-if="BADGED_STATUS.includes(rule.status)" :status="rule.status" />
            <ChevronRight :size="12" class="subtle" />
          </span>
          <span class="steps">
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

.step.trigger {
  border-color: var(--vr-color-border-strong);
  background: var(--vr-color-chip-bg);
  font-family: var(--vr-font-mono);
}
</style>
