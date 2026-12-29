<script setup lang="ts">
import { t } from '../../../shared/lib/i18n/i18n';
import { VButton, vTooltip } from '../../../shared/ui/kit';
import type { Stage } from '../model/blueprint';

defineProps<{ stages: Stage[] }>();
defineEmits<{ add: [key: string] }>();

function drag(event: DragEvent, key: string) {
  if (!event.dataTransfer) return;
  event.dataTransfer.setData('application/berth-step', key);
  event.dataTransfer.effectAllowed = 'copy';
}
</script>

<template>
  <div class="palette" data-testid="factory-palette">
    <VButton v-for="stage in stages" :key="stage.id" v-tooltip="stage.role" class="step" severity="secondary" size="small" draggable="true"
      :data-testid="'factory-palette-' + stage.id" @click="$emit('add', stage.id)" @dragstart="drag($event, stage.id)">
      {{ stage.id }}
    </VButton>
    <VButton v-for="kind in ['human', 'end']" :key="kind" class="step" severity="secondary" size="small" draggable="true"
      :data-testid="'factory-palette-' + kind" @click="$emit('add', ':' + kind)" @dragstart="drag($event, ':' + kind)">
      {{ kind === 'human' ? t('factory.flow.gate') : t('factory.editor.end') }}
    </VButton>
  </div>
</template>

<style scoped>
.palette { display: flex; flex-direction: column; flex: 0 0 9rem; gap: var(--vr-space-2); padding: var(--vr-space-2); overflow: auto; border-right: 1px solid var(--vr-color-border); }
.palette .step { flex: none; cursor: grab; min-height: 32px; padding-inline: var(--vr-space-2); overflow-wrap: anywhere; }
@container (max-width: 900px) {
  .palette { flex: none; flex-flow: row wrap; gap: var(--vr-space-1); max-height: 24dvh; border: 0; border-bottom: 1px solid var(--vr-color-border); }
  .palette .step { max-width: 100%; }
}
</style>
