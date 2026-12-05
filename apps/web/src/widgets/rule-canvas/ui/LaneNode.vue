<script setup lang="ts">
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { VButton, vTooltip } from '../../../shared/ui/kit';
import { useSelectRule } from '../lib/select-scope';
import type { LaneNodeData } from '../lib/layout';

defineProps<{ data: LaneNodeData }>();
const { t } = useI18n();
const select = useSelectRule();
</script>

<template>
  <div class="lane" :style="{ width: `${data.width}px`, height: `${data.height}px` }" :data-selected="data.selected || undefined" data-testid="rule-lane">
    <div class="head">
      <VButton v-tooltip="t('rules.select', { name: data.name })" class="name" text size="small" severity="secondary" :label="data.name" :aria-pressed="data.selected" data-testid="rule-lane-name" @click="select(data.ruleKey)" />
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
