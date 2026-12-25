<script setup lang="ts">
import { computed } from 'vue';
import { LaunchModelEffortPicker, profileDefaults } from '../../../entities/session';
import type { AgentKindDefault } from '../../../shared/config/settings/schema';
import { useSettings } from '../../../shared/config/settings/store';
import { t } from '../../../shared/lib/i18n/i18n';
import { RotateCcw } from '../../../shared/ui/icons';
import { VIconButton } from '../../../shared/ui/kit';

const props = defineProps<{ id: string; label: string }>();
const { values, launchSettingsReady, setMany } = useSettings();
const configured = computed(() => profileDefaults(values.value, props.id));
const canReset = computed(() => !!(configured.value.model?.trim() || configured.value.effort?.trim()));

function save(defaults: AgentKindDefault) {
  if (!launchSettingsReady.value) return;
  const model = defaults.model?.trim();
  const effort = defaults.effort?.trim();
  setMany({ 'sessions.profile_defaults': {
    ...values.value['sessions.profile_defaults'],
    [props.id]: { ...(model ? { model } : {}), ...(effort ? { effort } : {}) },
  } });
}
</script>

<template>
  <div class="profile-defaults" :data-testid="`profile-defaults-${id}`">
    <LaunchModelEffortPicker v-if="launchSettingsReady" :harness="id" :model="configured.model" :effort="configured.effort"
      :profile-label="label" :trigger-testid="`agent-${id}-default-pair`" @change="save" />
    <b v-else class="profile-name">{{ label }}</b>
    <VIconButton v-if="launchSettingsReady && canReset" class="profile-reset" :label="t('settings.providers.resetProfileDefaults', { name: label })"
      size="small" :data-testid="`agent-${id}-defaults-reset`" @click="save({})">
      <template #icon><RotateCcw :size="14" aria-hidden="true" /></template>
    </VIconButton>
  </div>
</template>

<style scoped>
.profile-defaults { display: flex; align-items: center; gap: var(--vr-space-1); min-width: 0; max-width: 100%; }
.profile-name { min-width: 0; overflow-wrap: anywhere; font-size: var(--vr-font-size-sm); }
@media (pointer: coarse) {
  .profile-defaults .profile-reset { flex: none; width: var(--vr-size-touch); min-width: var(--vr-size-touch); min-height: var(--vr-size-touch); }
}
</style>
