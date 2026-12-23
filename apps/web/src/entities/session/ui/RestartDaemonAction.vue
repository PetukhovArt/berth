<script setup lang="ts">
import { ref } from 'vue';
import { invoke, isDesktop } from '../../../bridge';
import { t } from '../../../shared/lib/i18n/i18n';
import { VButton } from '../../../shared/ui/kit';
import { describeError } from '../model/berth';

const props = defineProps<{ available: boolean }>();
const busy = ref(false);
const failure = ref<string | null>(null);

async function restartDaemon() {
  if (!isDesktop || !props.available || busy.value) return;
  busy.value = true;
  failure.value = null;
  try {
    await invoke('app_daemon_update');
  } catch (error) {
    failure.value = describeError(error);
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <div v-if="isDesktop && (available || busy || failure !== null)" class="restart">
    <template v-if="available || busy">
      <p class="warning">{{ t('agents.notices.daemonRestartWarning') }}</p>
      <VButton
        :label="t('agents.notices.restartDaemon')"
        severity="danger"
        size="small"
        :loading="busy"
        :disabled="busy"
        data-testid="restart-daemon"
        @click="restartDaemon"
      />
    </template>
    <p v-if="failure !== null" class="failure" role="alert">{{ t('agents.notices.daemonRestartFailed', { error: failure }) }}</p>
  </div>
</template>

<style scoped>
.restart {
  display: grid;
  justify-items: start;
  gap: var(--vr-space-2);
}

.warning,
.failure {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  overflow-wrap: anywhere;
}

.warning {
  color: var(--vr-color-text);
}

.failure {
  color: var(--vr-color-danger);
}
</style>
