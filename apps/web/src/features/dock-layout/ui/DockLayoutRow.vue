<script setup lang="ts">
import SettingField from '../../../shared/ui/SettingField.vue';
import { ExternalLink, RotateCcw } from '../../../shared/ui/icons';
import { VButton, VMessage, vTooltip } from '../../../shared/ui/kit';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { describeFailure } from '../../../shared/lib/config-file/parse';
import { resetDockLayout } from '../../../shared/model/dock';
import { canOpenLayoutExternal, layoutIoError, layoutParseError, openLayoutExternal } from '../../../shared/model/layoutFile';

const { t } = useI18n();
</script>

<template>
  <SettingField :label="t('settings.layout.label')" :details="t('settings.layout.description')" data-testid="dock-layout">
    <template #meta>
      <VMessage v-if="layoutParseError" severity="error" data-testid="layout-parse-error">{{ t('settings.layout.parseError') }} {{ describeFailure(layoutParseError) }}</VMessage>
      <VMessage v-if="layoutIoError" severity="error" data-testid="layout-io-error">{{ layoutIoError }}</VMessage>
    </template>
    <VButton size="small" severity="secondary" :label="t('settings.layout.reset')" data-testid="dock-layout-reset" @click="resetDockLayout">
      <template #icon><RotateCcw :size="14" /></template>
    </VButton>
    <span v-tooltip="canOpenLayoutExternal ? undefined : t('settings.appOnly')">
      <VButton size="small" severity="secondary" text :label="t('settings.layout.openJson')" :disabled="!canOpenLayoutExternal" data-testid="dock-layout-open" @click="openLayoutExternal">
        <template #icon><ExternalLink :size="14" /></template>
      </VButton>
    </span>
  </SettingField>
</template>
