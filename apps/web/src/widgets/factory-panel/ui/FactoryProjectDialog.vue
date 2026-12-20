<script setup lang="ts">
import { computed, reactive, watch } from 'vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { VButton, VCheckbox, VDialog, VInputText, VMessage, VSelect } from '../../../shared/ui/kit';
import { formatTrackerRef, formatTrackerSpec, type DiscoveredBlueprint, type FactoryProjectConfig, type FactoryRow } from '../model/intake';

const props = defineProps<{
  visible: boolean;
  adding: boolean;
  projectId: string | null;
  rows: FactoryRow[];
  availableRows: FactoryRow[];
  blueprints: DiscoveredBlueprint[];
  busy: boolean;
  error: string;
}>();

const emit = defineEmits<{
  'update:visible': [value: boolean];
  'update:projectId': [value: string | null];
  save: [id: string, config: FactoryProjectConfig];
}>();

const editingRow = computed(() => props.rows.find(row => row.id === props.projectId) ?? null);
const availableOptions = computed(() => props.availableRows.map(row => ({
  label: `${row.name} · ${row.ownWorkspaceName}`,
  value: row.id,
})));

const form = reactive<FactoryProjectConfig>({
  tracker: '',
  forge: '',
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

const profileOptions = [
  { label: 'Lite', value: 'lite' },
  { label: 'Full', value: 'full' },
];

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
  ...props.blueprints.map(bp => ({
    label: `${bp.name} (${bp.profile})${bp.snapshot ? ' · snapshot' : ''}`,
    value: bp.path,
  })),
]);

const isJira = computed(() => form.tracker.trim().toLowerCase().startsWith('jira:'));
const showForge = computed(() => isJira.value || Boolean(form.forge.trim()));

function fillForm(row: FactoryRow) {
  form.tracker = formatTrackerSpec(row.binding) || row.detectedTracker || '';
  const boundForge = formatTrackerRef(row.binding?.forges?.[0]);
  form.forge = boundForge || (form.tracker.toLowerCase().startsWith('jira:') ? row.detectedTracker : '');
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
}

watch(() => [props.visible, props.projectId] as const, ([open]) => {
  if (open && editingRow.value) fillForm(editingRow.value);
}, { immediate: true });

watch(isJira, (jira) => {
  if (jira && !form.forge.trim() && editingRow.value?.detectedTracker) {
    form.forge = editingRow.value.detectedTracker;
  }
});

function submit() {
  if (!props.projectId) return;
  emit('save', props.projectId, { ...form });
}
</script>

<template>
  <VDialog
    :visible="visible"
    modal
    :header="adding ? t('factory.control.addProjectTitle') : (editingRow ? t('factory.control.configureTitle', { name: editingRow.name }) : '')"
    :style="{ width: 'min(36rem, 96vw)' }"
    :draggable="false"
    data-testid="factory-configure-dialog"
    @update:visible="emit('update:visible', $event)"
  >
    <form v-if="editingRow" class="config-form" @submit.prevent="submit">
      <label v-if="adding" class="field">
        <span>{{ t('factory.preview.projects') }}</span>
        <VSelect :model-value="projectId" :options="availableOptions" option-label="label" option-value="value" size="small" data-testid="factory-config-project" @update:model-value="emit('update:projectId', $event)" />
      </label>
      <p class="hint">{{ t('factory.control.configureHint', { workspace: editingRow.ownWorkspaceName }) }}</p>
      <label class="field">
        <span>{{ t('factory.control.tracker') }}</span>
        <VInputText v-model="form.tracker" class="vr-outline-field" size="small" :placeholder="t('factory.control.trackerPlaceholder')" data-testid="factory-config-tracker" />
      </label>
      <label v-if="showForge" class="field">
        <span>{{ t('factory.control.forge') }}</span>
        <VInputText v-model="form.forge" class="vr-outline-field" size="small" :placeholder="t('factory.control.forgePlaceholder')" data-testid="factory-config-forge" />
      </label>
      <p v-if="isJira" class="hint">{{ t('factory.control.jiraTakeHint', { project: editingRow.name }) }}</p>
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
        <VButton type="button" text severity="secondary" size="small" :label="t('factory.control.cancel')" :disabled="busy" @click="emit('update:visible', false)" />
        <VButton type="submit" size="small" :label="t('factory.control.saveApply')" :loading="busy" :disabled="!form.tracker.trim() || (isJira && !form.forge.trim())" data-testid="factory-config-save" />
      </footer>
    </form>
  </VDialog>
</template>

<style scoped>
.config-form { display: flex; flex-direction: column; gap: var(--vr-space-3); font-size: var(--vr-font-size-sm); }
.hint { margin: 0; color: var(--vr-color-text-muted); font-size: var(--vr-font-size-xs); line-height: 1.5; }
.field { display: flex; flex-direction: column; gap: var(--vr-space-1); }
.field > span { color: var(--vr-color-text-muted); font-size: var(--vr-font-size-xs); }
.grid-two { display: grid; grid-template-columns: 1fr 1fr; gap: var(--vr-space-3); }
.grid-three { display: grid; grid-template-columns: 1fr 1fr 1fr; gap: var(--vr-space-3); }
.checks { display: flex; flex-direction: column; gap: var(--vr-space-2); }
.check { display: flex; align-items: center; gap: var(--vr-space-2); cursor: pointer; }
.actions { display: flex; justify-content: flex-end; gap: var(--vr-space-2); padding-top: var(--vr-space-2); }
</style>
