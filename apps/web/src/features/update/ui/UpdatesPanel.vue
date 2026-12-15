<script setup lang="ts">
import { computed, onMounted } from 'vue';
import { RefreshCw, RotateCw } from '../../../shared/ui/icons';
import { t } from '../../../shared/lib/i18n/i18n';
import { VButton } from '../../../shared/ui/kit';
import { busy } from '../model/state';
import { currentVersion, latestVersion, loadVersions, runUpdate, unmanagedDevBuild, updateAction, updateClickable } from '../model/versions';

const latestText = computed(() => {
  const latest = latestVersion.value;
  if (latest.state === 'known') return latest.text;
  if (latest.state === 'failed') return t('update.versions.failed', { error: latest.error });
  if (latest.state === 'checking') return t('update.versions.checking');
  if (latest.state === 'unavailable') return t('update.versions.unavailable');
  if (latest.state === 'unchecked') return t('update.versions.unchecked');
  return t('update.versions.unknown');
});

const label = computed(() => {
  const action = updateAction.value;
  if (action === 'check') return t('update.versions.check');
  if (action === 'preparing') return t('update.versions.preparing');
  return t('update.chip.update');
});

onMounted(() => void loadVersions());
</script>

<template>
  <div class="row vr-field" data-testid="updates-current">
    <div class="meta">
      <span class="label">{{ t('update.versions.current') }}</span>
      <p class="description">{{ t('update.versions.currentHint') }}</p>
    </div>
    <div class="control">
      <span class="value" data-testid="updates-current-version">{{ currentVersion ?? t(unmanagedDevBuild ? 'update.versions.devBuild' : 'update.versions.unknown') }}</span>
    </div>
  </div>
  <div class="row vr-field" data-testid="updates-latest">
    <div class="meta">
      <span class="label">{{ t('update.versions.latest') }}</span>
      <p class="description">{{ t('update.versions.latestHint') }}</p>
    </div>
    <div class="control">
      <span class="value" :class="{ danger: latestVersion.state === 'failed' }" :data-state="latestVersion.state" data-testid="updates-latest-version">{{ latestText }}</span>
    </div>
  </div>
  <div v-if="updateAction" class="row vr-field" data-testid="updates-action">
    <div class="meta">
      <p class="description">{{ t('update.chip.updateHint') }}</p>
    </div>
    <div class="control">
      <VButton
        size="small"
        :severity="updateAction === 'check' ? 'secondary' : undefined"
        :label="label"
        :disabled="busy || !updateClickable"
        data-testid="updates-update"
        @click="runUpdate"
      >
        <template #icon>
          <RefreshCw v-if="updateAction === 'check'" :size="14" aria-hidden="true" />
          <RotateCw v-else :size="14" aria-hidden="true" />
        </template>
      </VButton>
    </div>
  </div>
</template>

<style scoped>
.row {
  padding: var(--vr-space-4) 0;
  border-bottom: 1px solid var(--vr-color-border);
}

.meta {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-1);
  min-width: 0;
}

.label {
  font-weight: 600;
}

.description {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.control {
  display: flex;
  align-items: center;
  min-width: 0;
}

.value {
  overflow-wrap: anywhere;
}

.danger {
  color: var(--vr-color-danger);
}
</style>
