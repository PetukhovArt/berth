<script setup lang="ts">
import { computed } from 'vue';
import { useBerth, useOpenWorkspace } from '../../../entities/session';
import { openFactory } from '../../../entities/factory';
import { ProjectActions } from '../../../features/manage-workspace';
import { leaveSettings } from '../../../shared/model/nav';
import { t } from '../../../shared/lib/i18n/i18n';
import { VButton, VMessage, VToggleSwitch } from '../../../shared/ui/kit';
import { useIntakes } from '../model/intake';
import { factoryMode, previewActive, selectedProject } from '../model/preview';

const berth = useBerth();
const current = useOpenWorkspace();
const workspace = computed(() => current.value ?? berth?.tree.value[0]?.id);
const { rows, busy, loading, error, overlap, refresh, toggle } = useIntakes();

async function show(id: string, preview: boolean) {
  selectedProject.value = id;
  previewActive.value = preview;
  factoryMode.value = 'graph';
  await leaveSettings();
  openFactory();
}
</script>

<template>
  <section class="settings" data-testid="factory-settings-panel">
    <header>
      <h2>{{ t('factory.title') }}</h2>
      <ProjectActions v-if="workspace" :workspace-id="workspace" />
      <VButton text severity="secondary" size="small" :label="t('factory.refresh')" :loading="loading" :disabled="busy" @click="refresh" />
    </header>
    <p>{{ t('factory.control.policy') }}</p>
    <VMessage v-if="error" severity="error">{{ error }}</VMessage>
    <VMessage v-if="overlap" severity="warn">{{ t('factory.control.overlap') }}</VMessage>
    <div v-for="row in rows" :key="row.id" class="project" :data-testid="'factory-project-' + row.id">
      <VToggleSwitch :model-value="row.enabled" :disabled="busy || loading || !row.entry || (!!row.problem && !row.enabled)"
        :aria-label="t('factory.control.switch', { name: row.name })" :data-testid="'factory-intake-' + row.id" @update:model-value="toggle(row.id, $event)" />
      <div class="summary">
        <strong>{{ row.name }}</strong> · {{ row.workspace }}
        <template v-if="row.entry">
          <small>{{ [row.entry.source.tracker, row.label, row.entry.source.revision.slice(0, 8)].filter(Boolean).join(' · ') }}</small>
          <small>{{ [row.entry.coordinator.harness, row.entry.coordinator.model, row.entry.coordinator.effort, row.entry.coordinator.base].filter(Boolean).join(' · ') }}</small>
        </template>
        <small v-if="row.problem && row.problem !== t('factory.control.overlap')">{{ row.problem }}</small>
      </div>
      <VButton v-if="row.entry" size="small" :label="t('factory.control.monitor')" :data-testid="'factory-monitor-' + row.id" @click="show(row.id, false)" />
      <VButton size="small" severity="secondary" :label="t('factory.preview.title')" :data-testid="'preview-edit-' + row.id" @click="show(row.id, true)" />
    </div>
  </section>
</template>

<style scoped>
.settings { padding: var(--vr-space-4); font-size: var(--vr-font-size-sm); }
header, .project { display: flex; flex-wrap: wrap; align-items: center; gap: var(--vr-space-3); }
h2, .summary { flex: 1; margin: 0; min-width: 12em; overflow-wrap: anywhere; }
h2 { font-size: var(--vr-font-size-lg); }
p, small { color: var(--vr-color-text-muted); line-height: 1.5; }
small { display: block; font-size: var(--vr-font-size-xs); }
.project { padding: var(--vr-space-4) 0; border-top: 1px solid var(--vr-color-border); }
</style>
