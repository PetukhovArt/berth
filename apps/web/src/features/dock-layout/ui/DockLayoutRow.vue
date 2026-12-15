<script setup lang="ts">
import SettingLabel from '../../../shared/ui/SettingLabel.vue';
import { ExternalLink, RotateCcw } from '../../../shared/ui/icons';
import { VButton, VMessage, vTooltip } from '../../../shared/ui/kit';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { describeFailure } from '../../../shared/lib/config-file/parse';
import { resetDockLayout } from '../../../shared/model/dock';
import { canOpenLayoutExternal, layoutIoError, layoutParseError, openLayoutExternal } from '../../../shared/model/layoutFile';

const { t } = useI18n();
</script>

<template>
  <div class="row vr-field" data-testid="dock-layout">
    <div class="meta">
      <SettingLabel :label="t('settings.layout.label')" :details="t('settings.layout.description')" />
      <VMessage v-if="layoutParseError" severity="error" size="small" data-testid="layout-parse-error">{{ t('settings.layout.parseError') }} {{ describeFailure(layoutParseError) }}</VMessage>
      <VMessage v-if="layoutIoError" severity="error" size="small" data-testid="layout-io-error">{{ layoutIoError }}</VMessage>
    </div>
    <div class="control">
      <VButton size="small" severity="secondary" :label="t('settings.layout.reset')" data-testid="dock-layout-reset" @click="resetDockLayout">
        <template #icon><RotateCcw :size="14" /></template>
      </VButton>
      <span v-tooltip="canOpenLayoutExternal ? undefined : t('settings.appOnly')">
        <VButton size="small" severity="secondary" text :label="t('settings.layout.openJson')" :disabled="!canOpenLayoutExternal" data-testid="dock-layout-open" @click="openLayoutExternal">
          <template #icon><ExternalLink :size="14" /></template>
        </VButton>
      </span>
    </div>
  </div>
</template>

<style scoped>
.row {
  align-items: center;
  padding: var(--vr-space-2) 0;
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
  overflow-wrap: anywhere;
}

.control {
  display: flex;
  flex-wrap: wrap;
  gap: var(--vr-space-2);
  align-items: center;
}
</style>
