<script setup lang="ts">
import { Plus } from '../../../shared/ui/icons';
import { vTooltip, VIconButton } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { startNewSession } from '../../../features/new-session';
</script>

<template>
  <VIconButton class="new-tab" :label="t('agents.newSession.action')" data-testid="dock-new-session" @click="startNewSession">
    <template #icon><Plus :size="14" /></template>
  </VIconButton>
</template>

<style scoped>
.new-tab {
  flex: none;
  width: var(--vr-size-control);
  height: var(--vr-size-control);
}
</style>
