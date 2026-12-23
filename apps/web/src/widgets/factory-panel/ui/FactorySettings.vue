<script setup lang="ts">
import { computed, ref } from 'vue';
import { useBerth, useOpenWorkspace } from '../../../entities/session';
import { openFactory } from '../../../entities/factory';
import { ProjectActions } from '../../../features/manage-workspace';
import { leaveSettings } from '../../../shared/model/nav';
import { t } from '../../../shared/lib/i18n/i18n';
import { VButton, VMessage, VToggleSwitch } from '../../../shared/ui/kit';
import { useIntakes, type FactoryProjectConfig } from '../model/intake';
import { factoryMode, previewActive, selectedProject } from '../model/preview';
import FactoryProjectDialog from './FactoryProjectDialog.vue';

const berth = useBerth();
const current = useOpenWorkspace();
const workspace = computed(() => current.value ?? berth?.tree.value[0]?.id);
const { rows, loaded, blueprints, pendingRules, busy, loading, error, overlap, refresh, toggle, approveAllPending, configureProject, removeFromFactory } = useIntakes();

const factoryRows = computed(() => rows.value.filter(row => row.inFactory));
const availableRows = computed(() => rows.value.filter(row => !row.inFactory));

const editingId = ref<string | null>(null);
const adding = ref(false);
const removingId = ref<string | null>(null);
const dialogVisible = computed({
  get: () => editingId.value !== null,
  set: (value: boolean) => {
    if (!value) {
      editingId.value = null;
      adding.value = false;
    }
  },
});

function openEditor(id: string, isAdding: boolean) {
  adding.value = isAdding;
  removingId.value = null;
  editingId.value = id;
}

function openAddToFactory() {
  const first = availableRows.value[0];
  if (first) openEditor(first.id, true);
}

async function saveConfig(id: string, config: FactoryProjectConfig) {
  const ok = await configureProject(id, config);
  if (ok) {
    editingId.value = null;
    adding.value = false;
  }
}

async function confirmRemove(id: string) {
  const ok = await removeFromFactory(id);
  if (ok) removingId.value = null;
}

async function show(id: string) {
  selectedProject.value = id;
  previewActive.value = false;
  factoryMode.value = 'graph';
  await leaveSettings();
  openFactory();
}
</script>

<template>
  <section class="settings" data-testid="factory-settings-panel">
    <header>
      <h2>{{ t('factory.title') }}</h2>
      <VButton v-if="availableRows.length" size="small" :label="t('factory.control.addProject')" :disabled="busy" data-testid="factory-add-project" @click="openAddToFactory" />
      <ProjectActions v-if="workspace" :workspace-id="workspace" @added="refresh" />
      <VButton text severity="secondary" size="small" :label="t('factory.refresh')" :loading="loading" :disabled="busy" @click="refresh" />
    </header>
    <p>{{ t('factory.control.policy') }}</p>
    <VMessage v-if="error" severity="error">{{ error }}</VMessage>
    <div v-if="pendingRules.length" class="pending-bar" data-testid="factory-pending-banner">
      <span>{{ t('factory.control.pendingBanner', { count: pendingRules.length }) }}</span>
      <VButton size="small" :label="t('factory.control.approveAll', { count: pendingRules.length })" :loading="busy" data-testid="factory-approve-all" @click="approveAllPending" />
    </div>
    <VMessage v-if="overlap" severity="warn">{{ t('factory.control.overlap') }}</VMessage>
    <p v-if="loaded && !factoryRows.length" class="empty" data-testid="factory-settings-empty">{{ t('factory.control.emptyProjects') }}</p>
    <div v-for="row in factoryRows" :key="row.id" class="project" :data-testid="'factory-project-' + row.id">
      <VToggleSwitch :model-value="row.enabled" :disabled="busy || loading || !row.entry || (!!row.problem && !row.enabled)"
        :aria-label="t('factory.control.switch', { name: row.name })" :data-testid="'factory-intake-' + row.id" @update:model-value="toggle(row.id, $event)" />
      <div class="summary">
        <strong>{{ row.name }}</strong> · {{ row.workspace }}
        <template v-if="row.entry">
          <small>{{ [row.entry.source.tracker, row.label, row.entry.source.revision.slice(0, 8)].filter(Boolean).join(' · ') }}</small>
          <small>{{ [row.profile, row.entry.coordinator.harness, row.entry.coordinator.model, row.entry.coordinator.effort, row.entry.coordinator.base].filter(Boolean).join(' · ') }}</small>
        </template>
        <small v-if="row.problem && row.problem !== t('factory.control.overlap')">{{ row.problem }}</small>
      </div>
      <VButton size="small" severity="secondary" :label="t('factory.control.configure')" :disabled="busy" :data-testid="'factory-configure-' + row.id" @click="openEditor(row.id, false)" />
      <VButton v-if="row.entry" size="small" :label="t('factory.control.monitor')" :data-testid="'factory-monitor-' + row.id" @click="show(row.id)" />
      <VButton size="small" text severity="danger" :label="t('factory.control.remove')" :disabled="busy" :data-testid="'factory-remove-' + row.id" @click="removingId = row.id" />
      <div v-if="removingId === row.id" class="confirm-remove" role="alertdialog" :aria-label="t('factory.control.removeConfirmTitle')" :data-testid="'factory-remove-confirm-' + row.id">
        <span>{{ t('factory.control.removeConfirm', { name: row.name }) }}</span>
        <VButton size="small" severity="danger" :label="t('factory.control.removeAction')" :loading="busy" :data-testid="'factory-remove-yes-' + row.id" @click="confirmRemove(row.id)" />
        <VButton size="small" text severity="secondary" :label="t('factory.control.cancel')" :disabled="busy" @click="removingId = null" />
      </div>
    </div>

    <FactoryProjectDialog
      v-model:visible="dialogVisible"
      v-model:project-id="editingId"
      :adding="adding"
      :rows="rows"
      :available-rows="availableRows"
      :blueprints="blueprints"
      :busy="busy"
      :error="error"
      @save="saveConfig"
    />
  </section>
</template>

<style scoped>
.settings { padding-block: var(--vr-space-4) 0; font-size: var(--vr-font-size-sm); }
header, .project, .pending-bar { display: flex; flex-wrap: wrap; align-items: center; gap: var(--vr-space-3); }
.pending-bar { justify-content: space-between; padding: var(--vr-space-3); margin-bottom: var(--vr-space-3); border: 1px solid var(--vr-color-border); border-radius: var(--vr-radius-md); background: var(--vr-color-surface); }
h2, .summary { flex: 1; margin: 0; min-width: 12em; overflow-wrap: anywhere; }
h2 { font-size: var(--vr-font-size-lg); }
:root[data-vr-viewport='phone'] h2 { display: none; }
p, small { color: var(--vr-color-text-muted); line-height: 1.5; }
small { display: block; font-size: var(--vr-font-size-xs); }
.project { padding: var(--vr-space-4) 0; border-top: 1px solid var(--vr-color-border); }
.empty { padding: var(--vr-space-4) 0; border-top: 1px solid var(--vr-color-border); }
.confirm-remove { flex: 1 0 100%; display: flex; flex-wrap: wrap; align-items: center; gap: var(--vr-space-2); padding: var(--vr-space-2) var(--vr-space-3); border: 1px solid var(--vr-color-border); border-radius: var(--vr-radius-md); background: var(--vr-color-surface); font-size: var(--vr-font-size-xs); }
.confirm-remove > span { flex: 1; min-width: 14em; color: var(--vr-color-text-muted); }
</style>
