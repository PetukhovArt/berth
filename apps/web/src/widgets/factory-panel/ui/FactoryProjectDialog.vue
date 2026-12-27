<script setup lang="ts">
import { computed, reactive, shallowRef, watch } from 'vue';
import { LaunchModelEffortPicker } from '../../../entities/session';
import { t } from '../../../shared/lib/i18n/i18n';
import { VCheckbox, VDialog, VInputText, VMessage, VSelect } from '../../../shared/ui/kit';
import { formatTrackerRef, formatTrackerSpec, type DiscoveredBlueprint, type FactoryProjectConfig, type FactoryRow } from '../model/intake';
import DialogActions from '../../../shared/ui/DialogActions.vue';
import BlueprintEditor from './BlueprintEditor.vue';
import { graphProblem } from '../model/blueprintGraph';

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
  projectVersion: '',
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

const blueprintOptions = computed(() => props.blueprints.map(bp => ({
  label: [bp.name, bp.profile, bp.revision?.slice(0, 8)].filter(Boolean).join(' · '),
  value: bp.path,
})));
const baseline = shallowRef<FactoryProjectConfig>();
const problem = computed(() => form.blueprint ? graphProblem(form.blueprint) : t('factory.editor.missing'));
const orphan = computed(() => {
  const graph = form.blueprint;
  if (!graph || !baseline.value) return;
  const targets = new Set(baseline.value.blueprint?.states.map(state => state.id));
  for (const stage of graph.stages) {
    for (const exit of stage.exits) if (exit.to && exit.to !== stage.state) targets.add(exit.to);
  }
  for (const gate of graph.gates) {
    if (gate.approve !== gate.state) targets.add(gate.approve);
    if (gate.reject !== gate.state) targets.add(gate.reject);
  }
  for (const event of graph.events) if (event.to) targets.add(event.to);
  return graph.states.find(state => !targets.has(state.id) && state.id !== 'lite-plan');
});
const changes = computed(() => {
  const before = baseline.value;
  if (!before) return [];
  const names = new Set<string>();
  const old = before.blueprint;
  const next = form.blueprint;
  if (JSON.stringify({ ...before, blueprint: null }) !== JSON.stringify({ ...form, blueprint: null })) names.add(t('factory.preview.projects'));
  if (JSON.stringify(old?.events) !== JSON.stringify(next?.events)) names.add(t('factory.editor.events'));
  for (const key of ['states', 'stages', 'gates'] as const) {
    const previous = new Map(old?.[key].map(item => ['id' in item ? item.id : item.state, JSON.stringify(item)]));
    for (const item of next?.[key] ?? []) {
      const id = 'id' in item ? item.id : item.state;
      if (previous.get(id) !== JSON.stringify(item)) names.add(id);
      previous.delete(id);
    }
    for (const id of previous.keys()) names.add(id);
  }
  return [...names];
});

function copy<T extends FactoryProjectConfig | DiscoveredBlueprint['blueprint']>(value: T): T {
  return JSON.parse(JSON.stringify(value));
}

function chooseBlueprint(bp?: DiscoveredBlueprint) {
  form.blueprintPath = bp?.path ?? '';
  form.blueprint = bp?.blueprint && copy(bp.blueprint);
  if (bp) form.profile = bp.profile === 'lite' ? 'lite' : 'full';
}

function chooseProfile(profile: FactoryProjectConfig['profile']) {
  form.profile = profile;
  chooseBlueprint(props.blueprints.find(bp => bp.profile === profile && !bp.snapshot));
}

const isJira = computed(() => form.tracker.trim().toLowerCase().startsWith('jira:'));
const showForge = computed(() => isJira.value || Boolean(form.forge.trim()));

function fillForm(row: FactoryRow) {
  form.projectVersion = row.projectVersion;
  form.tracker = formatTrackerSpec(row.binding) || row.detectedTracker || '';
  const boundForge = formatTrackerRef(row.binding?.forges?.[0]);
  form.forge = boundForge || (form.tracker.toLowerCase().startsWith('jira:') ? row.detectedTracker : '');
  form.label = row.binding?.label ?? 'factory-inbox';
  form.mirrorLabels = row.binding?.mirror?.labels ?? false;
  form.mirrorComments = row.binding?.mirror?.comments ?? false;
  form.revision = row.entry?.source.revision;
  if (form.revision) chooseBlueprint(props.blueprints.find(bp => bp.snapshot && bp.revision === form.revision));
  else chooseProfile(row.profile);
  form.profile = row.profile;
  form.harness = row.entry?.coordinator.harness ?? 'codex';
  form.model = row.entry?.coordinator.model ?? '';
  form.effort = row.entry ? row.entry.coordinator.effort ?? '' : 'high';
  form.teamReview = Boolean(row.entry?.coordinator.base);
  form.base = row.entry?.coordinator.base ?? 'develop';
  baseline.value = copy(form);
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
  if (!props.projectId || !form.blueprint || problem.value || props.busy) return;
  emit('save', props.projectId, copy(form));
}
</script>

<template>
  <VDialog
    class="factory-dialog"
    :visible="visible"
    modal
    :header="adding ? t('factory.control.addProjectTitle') : (editingRow ? t('factory.control.configureTitle', { name: editingRow.name }) : '')"
    :style="{ width: '100vw', height: '100dvh', maxHeight: '100dvh', borderRadius: 0 }"
    :content-style="{ display: 'flex', flexDirection: 'column', minHeight: 0, flex: 1 }"
    :closable="!busy"
    :close-on-escape="!busy"
    :draggable="false"
    data-testid="factory-configure-dialog"
    @update:visible="emit('update:visible', $event)"
  >
    <BlueprintEditor v-if="visible && editingRow" :key="editingRow.id" :blueprint="form.blueprint" :profile="form.profile" :inert="busy">
    <div class="config-form">
      <label v-if="adding" class="vr-form-field">
        <span>{{ t('factory.preview.projects') }}</span>
        <VSelect :model-value="projectId" :options="availableOptions" option-label="label" option-value="value" data-testid="factory-config-project" @update:model-value="emit('update:projectId', $event)" />
      </label>
      <p class="hint">{{ t('factory.control.configureHint', { workspace: editingRow.ownWorkspaceName }) }}</p>
      <label class="vr-form-field">
        <span>{{ t('factory.control.tracker') }}</span>
        <VInputText v-model="form.tracker" class="vr-outline-field" :placeholder="t('factory.control.trackerPlaceholder')" data-testid="factory-config-tracker" />
      </label>
      <label v-if="showForge" class="vr-form-field">
        <span>{{ t('factory.control.forge') }}</span>
        <VInputText v-model="form.forge" class="vr-outline-field" :placeholder="t('factory.control.forgePlaceholder')" data-testid="factory-config-forge" />
      </label>
      <p v-if="isJira" class="hint">{{ t('factory.control.jiraTakeHint', { project: editingRow.name }) }}</p>
      <div class="grid-two">
        <label class="vr-form-field">
          <span>{{ t('factory.control.intakeLabel') }}</span>
          <VInputText v-model="form.label" class="vr-outline-field" data-testid="factory-config-label" />
        </label>
        <label class="vr-form-field">
          <span>{{ t('factory.preview.profile') }}</span>
          <VSelect :model-value="form.profile" :options="profileOptions" option-label="label" option-value="value" data-testid="factory-config-profile" @update:model-value="chooseProfile" />
        </label>
      </div>
      <label class="vr-form-field">
        <span>{{ t('factory.preview.blueprint') }}</span>
        <VSelect :model-value="form.blueprintPath" :options="blueprintOptions" option-label="label" option-value="value" data-testid="factory-config-blueprint" @update:model-value="chooseBlueprint(blueprints.find(bp => bp.path === $event))" />
      </label>
      <div class="grid-two">
        <label class="vr-form-field">
          <span>{{ t('factory.control.harness') }}</span>
          <VSelect v-model="form.harness" :options="harnessOptions" option-label="label" option-value="value" data-testid="factory-config-harness" />
        </label>
        <div class="vr-form-field">
          <span>{{ t('chat.quick.inferenceSettings') }}</span>
          <LaunchModelEffortPicker :harness="form.harness" :model="form.model" :effort="form.effort" trigger-testid="factory-config-pair" @change="Object.assign(form, $event)" />
        </div>
      </div>
      <div class="checks">
        <label class="check">
          <VCheckbox v-model="form.teamReview" binary input-id="factory-team-review" />
          <span>{{ t('factory.control.teamReview') }}</span>
        </label>
        <label v-if="form.teamReview" class="vr-form-field">
          <span>{{ t('factory.control.targetBranch') }}</span>
          <VInputText v-model="form.base" class="vr-outline-field" data-testid="factory-config-base" />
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
    </div>
    </BlueprintEditor>
    <VMessage v-if="problem || error" class="problem" severity="error">{{ problem || error }}</VMessage>
    <VMessage v-else-if="orphan" class="problem" severity="warn">{{ t('factory.editor.orphan', { name: orphan.id }) }}</VMessage>
    <DialogActions class="actions" :cancel-label="t('factory.control.cancel')" :confirm-label="t('factory.control.saveApply')" focus="none" :busy="busy" :disabled="!!problem || !editingRow || !form.tracker.trim() || (isJira && !form.forge.trim())" confirm-testid="factory-config-save" @cancel="!busy && emit('update:visible', false)" @confirm="submit">
      <template v-if="changes.length" #start>
        <small class="changes">{{ t('factory.preview.draft') }} · {{ changes.join(', ') }}</small>
      </template>
    </DialogActions>
  </VDialog>
</template>

<style scoped>
.config-form { display: flex; flex-direction: column; gap: var(--vr-space-3); font-size: var(--vr-font-size-sm); }
.hint { margin: 0; color: var(--vr-color-text-muted); font-size: var(--vr-font-size-xs); line-height: 1.5; }
.grid-two { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 10rem), 1fr)); gap: var(--vr-space-3); }
.grid-two > *, .config-form > * { min-width: 0; }
.problem, .changes { max-height: 12dvh; overflow: auto; overflow-wrap: anywhere; color: var(--vr-color-text-muted); }
.problem { flex: none; }
.checks { display: flex; flex-direction: column; gap: var(--vr-space-2); }
.check { display: flex; align-items: center; gap: var(--vr-space-2); cursor: pointer; }
.actions { padding-top: var(--vr-space-2); }
@media (pointer: coarse) {
  :global(.factory-dialog .p-dialog-title) { overflow-wrap: anywhere; min-width: 0; }
  :global(:root .p-dialog.factory-dialog :is(button, summary, .p-inputtext, .p-select, .p-multiselect)) {
    box-sizing: border-box;
    min-height: var(--vr-size-touch);
  }
  :global(:root .p-dialog.factory-dialog button.p-button) { min-width: var(--vr-size-touch); }
}
</style>
