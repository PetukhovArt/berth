<script setup lang="ts">
import { Bot } from '../../../shared/ui/icons';
import { VTag, vTooltip } from '../../../shared/ui/kit';
import type { DefinitionMark } from '../model/definitionMark';

defineProps<{ mark: DefinitionMark; compact?: boolean }>();
</script>

<template>
  <VTag v-tooltip="mark.tooltip" class="definition" :class="{ compact }" severity="secondary" rounded :aria-label="mark.tooltip" :data-state="mark.state" data-testid="definition-chip">
    <Bot :size="12" />
    <span v-if="!compact" class="label">{{ mark.label }}</span>
    <span v-if="mark.state === 'newer'" class="dot" />
    <span v-if="mark.mark && !compact" class="mark">{{ mark.mark }}</span>
  </VTag>
</template>

<style scoped>
.definition {
  flex: 0 1 auto;
  gap: 5px;
  min-width: 22px;
  max-width: 260px;
  height: 22px;
  padding: 0 8px;
  overflow: hidden;
  font-size: var(--vr-font-size-xs);
  font-weight: 400;
  white-space: nowrap;
}

.definition.compact {
  flex: none;
}

.label {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
}

.dot {
  flex: none;
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--vr-status-unseen);
}

.mark {
  flex: none;
}

.definition[data-state='newer'] .mark {
  color: var(--vr-status-unseen);
}

.definition[data-state='removed'] .mark {
  color: var(--vr-color-text-muted);
}
</style>
