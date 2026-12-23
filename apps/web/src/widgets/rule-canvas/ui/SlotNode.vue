<script setup lang="ts">
import { Handle, Position } from '@vue-flow/core';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { Plus } from '../../../shared/ui/icons';
import { VButton } from '../../../shared/ui/kit';
import { NODE_H, NODE_W, type SlotNodeData } from '../lib/layout';
import { useCanvasActions } from '../lib/select-scope';

defineProps<{ data: SlotNodeData }>();
const { t } = useI18n();
const actions = useCanvasActions();
</script>

<template>
  <div class="slot-node" :style="{ width: `${NODE_W}px`, height: `${NODE_H}px` }">
    <Handle type="target" :position="Position.Left" class="handle" :connectable="false" />
    <VButton
      class="slot"
      text
      severity="secondary"
      size="small"
      :disabled="data.disabled"
      :label="t('rules.edit.addStep')"
      :aria-label="t('rules.edit.addTo', { arm: data.at.seq.endsWith('.else') ? 'else' : 'then' })"
      aria-haspopup="menu"
      data-testid="rule-add-slot"
      :data-at="`${data.at.seq}:${data.at.index}`"
      @click.stop="actions.insert($event, data.ruleKey, data.at)"
    >
      <template #icon><Plus :size="12" /></template>
    </VButton>
    <Handle type="source" :position="Position.Right" class="handle" :connectable="false" />
  </div>
</template>

<style scoped>
.slot-node {
  display: flex;
}

.slot {
  flex: 1;
  border: 1px dashed var(--vr-color-border-strong);
  border-radius: var(--vr-radius-md);
  font-size: var(--vr-font-size-xs);
}

.handle {
  opacity: 0;
  pointer-events: none;
}
</style>
