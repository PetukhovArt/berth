<script setup lang="ts">
import { onMounted, shallowRef } from 'vue';
import { SquareTerminal } from '../../../shared/ui/icons';
import { VButton, VTag } from '../../../shared/ui/kit';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { invoke, isDesktop } from '../../../bridge';
import { switchMachine, type StartedTarget } from '../model/machines';

const { t } = useI18n();
const target = shallowRef<StartedTarget['target']>(null);
const leaving = shallowRef(false);

onMounted(async () => {
  if (isDesktop) target.value = (await invoke<StartedTarget>('remote_ssh_started').catch(() => null))?.target ?? null;
});

async function back() {
  leaving.value = true;
  try {
    await switchMachine('');
  } finally {
    leaving.value = false;
  }
}
</script>

<template>
  <span v-if="target" class="attached" data-testid="titlebar-attached">
    <VTag severity="info" rounded :value="t('hub.machines.attached', { destination: target.destination })">
      <template #icon><SquareTerminal :size="12" /></template>
    </VTag>
    <VButton v-if="target.source === 'setting'" :label="t('hub.machines.back')" size="small" text :loading="leaving" data-testid="titlebar-attached-back" @click="back" />
  </span>
</template>

<style scoped>
.attached {
  display: inline-flex;
  align-items: center;
  gap: var(--vr-space-1);
}
</style>
