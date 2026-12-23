<script setup lang="ts">
import { computed } from 'vue';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { Plus } from '../../../shared/ui/icons';
import { VButton, vTooltip } from '../../../shared/ui/kit';
import type { AddNodeData } from '../lib/layout';
import { useCanvasActions } from '../lib/select-scope';

const props = defineProps<{ data: AddNodeData }>();
const { t } = useI18n();
const actions = useCanvasActions();
const label = computed(() => (props.data.end ? t('rules.edit.addAtEnd') : t('rules.edit.addHere')));
</script>

<template>
  <VButton
    v-tooltip="label"
    class="add"
    rounded
    size="small"
    severity="secondary"
    :disabled="data.disabled"
    :aria-label="label"
    aria-haspopup="menu"
    data-testid="rule-add-step"
    :data-at="`${data.at.seq}:${data.at.index}`"
    @click.stop="actions.insert($event, data.ruleKey, data.at)"
  >
    <template #icon><Plus :size="12" :stroke-width="2.4" /></template>
  </VButton>
</template>

<style scoped>
.add {
  width: 16px;
  min-width: 0;
  height: 16px;
  padding: 0;
  border: 1px solid var(--vr-color-focus);
  background: var(--vr-color-surface-raised);
  color: var(--vr-color-text);
}
</style>
