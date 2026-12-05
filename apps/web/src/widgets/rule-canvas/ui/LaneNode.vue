<script setup lang="ts">
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { VButton, vTooltip } from '../../../shared/ui/kit';
import { useCanvasActions } from '../lib/select-scope';
import type { LaneNodeData } from '../lib/layout';

defineProps<{ data: LaneNodeData }>();
const { t } = useI18n();
const actions = useCanvasActions();
</script>

<template>
  <div class="lane" :style="{ width: `${data.width}px`, height: `${data.height}px` }" :data-selected="data.selected || undefined" data-testid="rule-lane">
    <div class="head">
      <VButton v-tooltip="t('rules.select', { name: data.name })" class="name" :class="{ wrong: data.problems > 0 }" text size="small" severity="secondary" :label="data.name" :aria-pressed="data.selected" data-testid="rule-lane-name" @click="actions.select(data.ruleKey)" />
      <span v-if="data.draft" v-tooltip="t('rules.edit.draftHere')" class="draft" role="img" :aria-label="t('rules.edit.draftHere')" data-testid="rule-lane-draft" />
      <span v-if="data.problems" class="problems" data-testid="rule-lane-problems">{{ t('rules.edit.problems', { count: data.problems }) }}</span>
      <span v-if="data.live" class="live" data-testid="rule-lane-live"><span class="dot" />{{ t('rules.live.lane') }}</span>
    </div>
  </div>
</template>

<style scoped>
.lane {
  position: relative;
  border-radius: var(--vr-radius-lg);
}

.lane[data-selected] {
  background: var(--vr-color-nav-active);
  box-shadow: inset 0 0 0 1px var(--vr-color-focus);
}

.head {
  position: absolute;
  top: 0;
  left: 2px;
  display: flex;
  align-items: center;
  gap: 6px;
  max-width: calc(100% - 4px);
}

.name {
  min-width: 0;
  color: var(--vr-color-text);
  font-size: var(--vr-font-size-xs);
  font-weight: 600;
}

.name.wrong {
  color: var(--vr-status-crashed);
}

.draft {
  flex: none;
  width: 7px;
  height: 7px;
  border-radius: var(--vr-radius-full);
  background: var(--vr-status-feedback);
}

.problems {
  flex: none;
  padding: 0 5px;
  border-radius: var(--vr-radius-full);
  background: var(--vr-tint-crashed);
  color: var(--vr-status-crashed);
  font-size: var(--vr-font-size-key);
  font-weight: 600;
  white-space: nowrap;
}

.live {
  display: inline-flex;
  flex: none;
  align-items: center;
  gap: 4px;
  color: var(--vr-status-running);
  font-size: var(--vr-font-size-key);
  white-space: nowrap;
}

.dot {
  width: 6px;
  height: 6px;
  border-radius: var(--vr-radius-full);
  background: currentcolor;
}
</style>
