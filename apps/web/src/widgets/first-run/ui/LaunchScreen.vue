<script setup lang="ts">
import { ref } from 'vue';
import { invoke, isDesktop, remoteConnection } from '../../../bridge';
import { t } from '../../../shared/lib/i18n/i18n';
import { copyText } from '../../../shared/lib/atlassian';
import { runAction } from '../../../shared/lib/commands/registry';
import { hostPlatform } from '../../../shared/lib/platform';
import { describeError, RestartDaemonAction } from '../../../entities/session';
import BrandMark from '../../../shared/ui/BrandMark.vue';
import RemoteConnectionStatus from '../../../shared/ui/RemoteConnectionStatus.vue';
import { VButton, VDialog } from '../../../shared/ui/kit';
import type { Launch } from '../model/launch';

const props = defineProps<{ launch: Exclude<Launch, { kind: 'ready' }> }>();
defineEmits<{ retry: [] }>();

const titles = {
  offline: 'workbench.launch.offlineTitle',
  incompatible: 'workbench.launch.incompatibleTitle',
  remote_unavailable: 'workbench.launch.remoteTitle',
} as const;
const descriptions = {
  offline: 'workbench.launch.offlineBody',
  incompatible: 'workbench.launch.incompatibleBody',
  remote_unavailable: 'workbench.launch.remoteBody',
} as const;

const diagnosticsOpen = ref(false);
const diagnostics = ref('');
const diagnosticsBusy = ref(false);
const diagnosticsError = ref('');

async function openDiagnostics() {
  if (props.launch.kind === 'starting' || diagnosticsBusy.value) return;
  diagnostics.value = props.launch.detail ?? t(descriptions[props.launch.kind]);
  diagnosticsError.value = '';
  diagnosticsOpen.value = true;
  if (!isDesktop) return;
  diagnosticsBusy.value = true;
  try {
    const report = await invoke<{ text: string }>('diagnostics_build');
    diagnostics.value += '\n\n' + report.text;
  } catch (error) {
    diagnosticsError.value = describeError(error);
  } finally {
    diagnosticsBusy.value = false;
  }
}
</script>

<template>
  <section class="launch" data-testid="launch-screen" :data-state="launch.kind">
    <div v-if="launch.kind === 'starting'" role="status" :aria-label="t('workbench.launch.starting')" data-testid="launch-starting">
      <BrandMark size="44px" />
    </div>
    <div v-else class="card">
      <div role="alert">
        <h1 class="title" data-testid="launch-title">{{ t(titles[launch.kind]) }}</h1>
        <template v-if="launch.kind === 'remote_unavailable' && (remoteConnection === 'authRejected' || remoteConnection === 'deviceRevoked')">
          <RemoteConnectionStatus hide-retry />
          <p class="body">{{ t('remote.connection.pairingHint') }}</p>
        </template>
        <p v-else class="body">{{ (launch.kind === 'incompatible' && launch.detail) || t(descriptions[launch.kind]) }}</p>
        <template v-if="launch.kind === 'incompatible'">
          <p v-if="launch.canUpdateApp" class="body">{{ t('workbench.launch.olderDesktop') }}</p>
          <p v-else-if="launch.canRestartDaemon" class="body">{{ t('workbench.launch.olderDaemon') }}</p>
          <p v-else class="body">{{ t('workbench.launch.olderDaemonManualRestart') }}</p>
        </template>
      </div>
      <div class="actions">
        <VButton :label="t('common.retry')" :disabled="remoteConnection === 'connecting'" data-testid="launch-retry" @click="$emit('retry')" />
        <VButton
          v-if="launch.kind === 'incompatible' && launch.canUpdateApp && isDesktop && (hostPlatform.selfUpdate || hostPlatform.releaseUpdate)"
          :label="t('update.action.update')"
          severity="secondary"
          data-testid="launch-update"
          @click="runAction('app.update')"
        />
        <VButton :label="t('workbench.launch.openDiagnostics')" severity="secondary" data-testid="launch-diagnostics" @click="openDiagnostics" />
      </div>
      <RestartDaemonAction v-if="launch.kind === 'incompatible'" :available="launch.canRestartDaemon" />
    </div>
    <VDialog v-model:visible="diagnosticsOpen" modal :header="t('workbench.launch.diagnosticsTitle')" :draggable="false" :style="{ width: '560px', maxWidth: '90vw' }">
      <p v-if="diagnosticsBusy" role="status">{{ t('common.loading') }}</p>
      <p v-if="diagnosticsError" role="alert">{{ diagnosticsError }}</p>
      <pre class="detail" data-testid="launch-detail">{{ diagnostics }}</pre>
      <template #footer>
        <VButton :label="t('common.copy')" severity="secondary" data-testid="launch-copy" @click="copyText(diagnostics)" />
      </template>
    </VDialog>
  </section>
</template>

<style scoped>
.launch {
  display: flex;
  flex: 1;
  align-items: center;
  justify-content: center;
  min-height: 0;
  min-width: 0;
}

.card {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
  width: min(480px, 100% - 2 * var(--vr-space-4));
  padding: 28px;
  background: var(--vr-color-surface);
  border-radius: 14px;
  box-shadow: var(--vr-shadow-dialog);
}

.title {
  margin: 0;
  font-size: var(--vr-font-size-lg);
  font-weight: 600;
  text-wrap: pretty;
  color: var(--vr-color-text);
}

.body {
  margin: var(--vr-space-2) 0 0;
  font-size: var(--vr-font-size-label);
  line-height: 1.5;
  overflow-wrap: anywhere;
  color: var(--vr-color-text-muted);
}

.detail {
  margin: 0;
  padding: var(--vr-space-3);
  max-height: 50vh;
  overflow: auto;
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-2xs);
  line-height: 1.6;
  color: var(--vr-color-text-muted);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  background: var(--vr-color-surface-sunken);
  border-radius: var(--vr-radius-md);
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--vr-space-2);
}
</style>
