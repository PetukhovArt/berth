<script setup lang="ts">
import { computed, reactive, ref } from 'vue';
import { useBerth, useOpenWorkspace } from '../../../entities/session';
import { openFactory } from '../../../entities/factory';
import { ProjectActions } from '../../../features/manage-workspace';
import { leaveSettings } from '../../../shared/model/nav';
import { t } from '../../../shared/lib/i18n/i18n';
import { VButton, VCheckbox, VDialog, VInputText, VMessage, VSelect, VToggleSwitch } from '../../../shared/ui/kit';
import { formatTrackerSpec, useIntakes, type FactoryProjectConfig } from '../model/intake';
import { factoryMode, previewActive, selectedProject } from '../model/preview';

const berth = useBerth();
const current = useOpenWorkspace();
const workspace = computed(() => current.value ?? berth?.tree.value[0]?.id);
const { rows, blueprints, pendingRules, busy, loading, error, overlap, refresh, toggle, approveAllPending, configureProject } = useIntakes();

const editingId = ref<string | null>(null);
const editingRow = computed(() => rows.value.find(row => row.id === editingId.value) ?? null);
const dialogVisible = computed({
  get: () => editingId.value !== null,
  set: (value: boolean) => { if (!value) editingId.value = null; },
});

const form = reactive<FactoryProjectConfig>({
  tracker: '',
  label: 'factory-inbox',
  mirrorLabels: false,
  mirrorComments: false,
  profile: 'lite',
  blueprintPath: '',
  harness: 'codex',
  model: '',
  effort: 'high',
  teamReview: true,
  base: 'develop',
});

const profileOptions = computed(() => [
  { label: 'Lite', value: 'lite' },
  { label: 'Full', value: 'full' },
]);

const harnessOptions = [
  { label: 'Codex', value: 'codex' },
  { label: 'Claude', value: 'claude' },
  { label: 'Antigravity', value: 'antigravity' },
  { label: 'Grok', value: 'grok' },
];

const effortOptions = [
  { label: 'High', value: 'high' },
  { label: 'Medium', value: 'medium' },
  { label: 'Low', value: 'low' },
];

const blueprintOptions = computed(() => [
  { label: t('factory.control.blueprintAuto'), value: '' },
  ...blueprints.value.map(bp => ({
    label: `${bp.name} (${bp.profile})${bp.snapshot ? ' · snapshot' : ''}`,
    value: bp.path,
  })),
]);

function openConfigure(id: string) {
  const row = rows.value.find(item => item.id === id);
  if (!row) return;
  form.tracker = formatTrackerSpec(row.binding) || row.detectedTracker || '';
  form.label = row.binding?.label ?? 'factory-inbox';
  form.mirrorLabels = row.binding?.mirror?.labels ?? false;
  form.mirrorComments = row.binding?.mirror?.comments ?? false;
  form.profile = row.profile;
  form.blueprintPath = '';
  form.harness = row.entry?.coordinator.harness ?? 'codex';
  form.model = row.entry?.coordinator.model ?? '';
  form.effort = row.entry?.coordinator.effort ?? 'high';
  form.teamReview = Boolean(row.entry?.coordinator.base);
  form.base = row.entry?.coordinator.base ?? 'develop';
  editingId.value = id;
}

async function saveConfig() {
  if (!editingId.value) return;
  const ok = await configureProject(editingId.value, { ...form });
  if (ok) editingId.value = null;
}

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
    <div v-if="pendingRules.length" class="pending-bar" data-testid="factory-pending-banner">
      <span>{{ t('factory.control.pendingBanner', { count: pendingRules.length }) }}</span>
      <VButton size="small" :label="t('factory.control.approveAll', { count: pendingRules.length })" :loading="busy" data-testid="factory-approve-all" @click="approveAllPending" />
    </div>
    <VMessage v-if="overlap" severity="warn">{{ t('factory.control.overlap') }}</VMessage>
    <div v-for="row in rows" :key="row.id" class="project" :data-testid="'factory-project-' + row.id">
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
      <VButton size="small" severity="secondary" :label="t('factory.control.configure')" :disabled="busy" :data-testid="'factory-configure-' + row.id" @click="openConfigure(row.id)" />
      <VButton v-if="row.entry" size="small" :label="t('factory.control.monitor')" :data-testid="'factory-monitor-' + row.id" @click="show(row.id, false)" />
      <VButton size="small" severity="secondary" :label="t('factory.preview.title')" :data-testid="'preview-edit-' + row.id" @click="show(row.id, true)" />
    </div>

    <VDialog
      v-model:visible="dialogVisible"
      modal
      :header="editingRow ? t('factory.control.configureTitle', { name: editingRow.name }) : ''"
      :style="{ width: 'min(36rem, 96vw)' }"
      :draggable="false"
      data-testid="factory-configure-dialog"
    >
      <form v-if="editingRow" class="config-form" @submit.prevent="saveConfig">
        <p class="hint">{{ t('factory.control.configureHint', { workspace: editingRow.ownWorkspaceName }) }}</p>
        <label class="field">
          <span>{{ t('factory.control.tracker') }}</span>
          <VInputText v-model="form.tracker" class="vr-outline-field" size="small" :placeholder="t('factory.control.trackerPlaceholder')" data-testid="factory-config-tracker" />
        </label>
        <div class="grid-two">
          <label class="field">
            <span>{{ t('factory.control.intakeLabel') }}</span>
            <VInputText v-model="form.label" class="vr-outline-field" size="small" data-testid="factory-config-label" />
          </label>
          <label class="field">
            <span>{{ t('factory.preview.profile') }}</span>
            <VSelect v-model="form.profile" :options="profileOptions" option-label="label" option-value="value" size="small" data-testid="factory-config-profile" />
          </label>
        </div>
        <label class="field">
          <span>{{ t('factory.preview.blueprint') }}</span>
          <VSelect v-model="form.blueprintPath" :options="blueprintOptions" option-label="label" option-value="value" size="small" data-testid="factory-config-blueprint" />
        </label>
        <div class="grid-three">
          <label class="field">
            <span>{{ t('factory.control.harness') }}</span>
            <VSelect v-model="form.harness" :options="harnessOptions" option-label="label" option-value="value" size="small" data-testid="factory-config-harness" />
          </label>
          <label class="field">
            <span>{{ t('factory.control.effort') }}</span>
            <VSelect v-model="form.effort" :options="effortOptions" option-label="label" option-value="value" size="small" data-testid="factory-config-effort" />
          </label>
          <label class="field">
            <span>{{ t('factory.control.model') }}</span>
            <VInputText v-model="form.model" class="vr-outline-field" size="small" :placeholder="t('factory.control.modelPlaceholder')" data-testid="factory-config-model" />
          </label>
        </div>
        <div class="checks">
          <label class="check">
            <VCheckbox v-model="form.teamReview" binary input-id="factory-team-review" />
            <span>{{ t('factory.control.teamReview') }}</span>
          </label>
          <label v-if="form.teamReview" class="field">
            <span>{{ t('factory.control.targetBranch') }}</span>
            <VInputText v-model="form.base" class="vr-outline-field" size="small" data-testid="factory-config-base" />
          </label>
          <label class="check">
            <VCheckbox v-model="form.mirrorLabels" binary input-id="factory-mirror-labels" />
            <span>{{ t('factory.control.mirrorLabels') }}</span>
          </label>
          <label class="check">
            <VCheckbox v-model="form.mirrorComments" binary input-id="factory-mirror-comments" />
            <span>{{ t('factory.control.mirrorComments') }}</span>
          </label>
        </div>
        <VMessage v-if="error" severity="error">{{ error }}</VMessage>
        <footer class="actions">
          <VButton type="button" text severity="secondary" size="small" :label="t('factory.control.cancel')" :disabled="busy" @click="editingId = null" />
          <VButton type="submit" size="small" :label="t('factory.control.saveApply')" :loading="busy" :disabled="!form.tracker.trim()" data-testid="factory-config-save" />
        </footer>
      </form>
    </VDialog>
  </section>
</template>

<style scoped>
.settings { padding: var(--vr-space-4); font-size: var(--vr-font-size-sm); }
header, .project, .pending-bar { display: flex; flex-wrap: wrap; align-items: center; gap: var(--vr-space-3); }
.pending-bar { justify-content: space-between; padding: var(--vr-space-3); margin-bottom: var(--vr-space-3); border: 1px solid var(--vr-color-border); border-radius: var(--vr-radius-md); background: var(--vr-color-surface); }
h2, .summary { flex: 1; margin: 0; min-width: 12em; overflow-wrap: anywhere; }
h2 { font-size: var(--vr-font-size-lg); }
p, small { color: var(--vr-color-text-muted); line-height: 1.5; }
small { display: block; font-size: var(--vr-font-size-xs); }
.project { padding: var(--vr-space-4) 0; border-top: 1px solid var(--vr-color-border); }
.config-form { display: flex; flex-direction: column; gap: var(--vr-space-3); font-size: var(--vr-font-size-sm); }
.hint { margin: 0; }
.field { display: flex; flex-direction: column; gap: var(--vr-space-1); }
.field > span { color: var(--vr-color-text-muted); font-size: var(--vr-font-size-xs); }
.grid-two { display: grid; grid-template-columns: 1fr 1fr; gap: var(--vr-space-3); }
.grid-three { display: grid; grid-template-columns: 1fr 1fr 1fr; gap: var(--vr-space-3); }
.checks { display: flex; flex-direction: column; gap: var(--vr-space-2); }
.check { display: flex; align-items: center; gap: var(--vr-space-2); cursor: pointer; }
.actions { display: flex; justify-content: flex-end; gap: var(--vr-space-2); padding-top: var(--vr-space-2); }
</style>
