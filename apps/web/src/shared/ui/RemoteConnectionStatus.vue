<script setup lang="ts">
import { remoteConnection, retryRemoteConnection } from '../../bridge';
import { t } from '../lib/i18n/i18n';
import { VButton } from './kit';

defineProps<{ hideRetry?: boolean }>();
</script>

<template>
  <div v-if="remoteConnection && remoteConnection !== 'connected'" class="connection" data-testid="remote-connection">
    <span role="status">{{ t(`remote.connection.${remoteConnection}`) }}</span>
    <VButton v-if="!hideRetry && remoteConnection !== 'connecting'" text size="small" severity="secondary" :label="t('common.retry')"
      data-testid="remote-retry" @click="retryRemoteConnection" />
  </div>
</template>

<style scoped>
.connection {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: center;
  gap: var(--vr-space-1);
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text);
}
.connection span { color: var(--vr-status-limit); }
</style>
