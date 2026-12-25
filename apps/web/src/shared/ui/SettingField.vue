<script setup lang="ts">
import SettingLabel from './SettingLabel.vue';
import type { SettingScope } from '../config/settings/schema';

defineProps<{ label: string; details?: string; fieldId?: string; settingKey?: string; scope?: SettingScope; restart?: boolean }>();
</script>

<template>
  <div class="field vr-field vr-settings-row">
    <div class="meta">
      <SettingLabel :label="label" :details="details" :field-id="fieldId" :setting-key="settingKey" :scope="scope" :restart="restart" />
      <slot name="meta" />
    </div>
    <div class="control"><slot /></div>
    <slot name="after" />
  </div>
</template>

<style scoped>
.field {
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

.control {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-2);
  min-width: 0;
}
</style>
