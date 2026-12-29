<script setup lang="ts">
import { t } from '../../../shared/lib/i18n/i18n';
import { VRowButton, vTooltip } from '../../../shared/ui/kit';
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
    <strong>{{ t('factory.flow.library') }}</strong>
    <VRowButton v-for="stage in stages" :key="stage.id" v-tooltip="stage.role" class="step" draggable="true"
      :data-testid="'factory-palette-' + stage.id" @click="$emit('add', stage.id)" @dragstart="drag($event, stage.id)">
      {{ stage.id }}
    </VRowButton>
    <VRowButton v-for="kind in ['human', 'end']" :key="kind" class="step" draggable="true" :class="kind"
      :data-testid="'factory-palette-' + kind" @click="$emit('add', ':' + kind)" @dragstart="drag($event, ':' + kind)">
      {{ kind === 'human' ? t('factory.flow.gate') : t('factory.editor.end') }}
    </VRowButton>
  </div>
</template>

<style scoped>
.palette { display: flex; flex-direction: column; flex: 0 0 9rem; gap: var(--vr-space-2); padding: var(--vr-space-2); overflow: auto; border-right: 1px solid var(--vr-color-border); }
.palette .step { flex: none; cursor: grab; border: 1px solid var(--vr-color-border); border-left: 3px solid var(--vr-color-text-muted); }
.palette .human { border-left-color: var(--vr-status-feedback); }
.palette .end { border-left-color: var(--vr-status-live); }
.palette .step:hover { border-color: var(--vr-status-running); }
@container (max-width: 900px) {
  .palette .step { width: auto; }
  .palette { flex: none; flex-direction: row; align-items: center; white-space: nowrap; border: 0; border-bottom: 1px solid var(--vr-color-border); }
}
</style>
