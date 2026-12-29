<script setup lang="ts">
import { useLaunchProviders } from '../../../shared/api/providers';
import { computed, reactive, ref, shallowRef, watch } from 'vue';
import { daemonMachineName, LaunchModelEffortPicker } from '../../../entities/session';
import { t } from '../../../shared/lib/i18n/i18n';
import { VButton, VCheckbox, VDialog, VInputText, VMessage, VSelect } from '../../../shared/ui/kit';
import { formatTrackerRef, formatTrackerSpec, type DiscoveredBlueprint, type FactoryProjectConfig, type FactoryRow } from '../model/intake';
import { provideProjectScope } from '../model/project-scope';
import DialogActions from '../../../shared/ui/DialogActions.vue';
import BlueprintEditor from './BlueprintEditor.vue';
import { blankBlueprint } from '../model/blueprintPalette';
import { useFactory } from '../model/factory';
import { entryState, graphProblem, sharedReviewer, unreachable } from '../model/blueprintGraph';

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

const mode = ref<'live' | 'edit' | 'simulate'>('edit');
const { data, failure, refresh } = useFactory();
const liveItems = computed(() => {
  const tracker = editingRow.value?.entry?.source.tracker;
  const snapshot = data.value;
  return tracker && snapshot ? [...snapshot.waiting, ...snapshot.byState.flatMap(g => g.items)].filter(item => item.key.startsWith(tracker + '#') || item.key.startsWith(tracker + '-')) : [];
});
const editingRow = computed(() => props.rows.find(row => row.id === props.projectId) ?? null);
const repo = computed(() => props.visible ? editingRow.value?.repo ?? null : null);
const machine = ref<string | null>(null);
provideProjectScope({ projectProviders: useLaunchProviders(repo).selectableProviders, personalMachine: machine });
watch(() => props.visible, async (open, _, onCleanup) => {
  if (!open) return;
  let current = true;
  onCleanup(() => { current = false; });
  const name = await daemonMachineName().catch(() => null);
  if (current) machine.value = name;
}, { immediate: true });
const liveFailure = computed(() => failure.value || data.value?.errors.join('\n'));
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

const custom = computed(() => form.blueprint?.name === 'custom');
const blueprintOptions = computed(() => props.blueprints.map(bp => ({
  label: [bp.name, bp.profile, bp.revision?.slice(0, 8)].filter(Boolean).join(' · '),
  value: bp.path,
})));
const baseline = shallowRef<FactoryProjectConfig>();
const library = computed(() => {
  const available = props.blueprints.filter(bp => !bp.snapshot && bp.profile === form.profile);
  const source = available.find(bp => bp.path === form.blueprintPath) ?? available[0] ?? props.blueprints.find(bp => !bp.snapshot);
  const stages = source?.blueprint.stages ?? [];
  const matching = stages.filter(stage => stage.id.startsWith('lite-') === (form.profile === 'lite'));
  return matching.length ? matching : stages;
});
const installed = computed(() => baseline.value?.revision && baseline.value.blueprint);
const dirty = computed(() => JSON.stringify(form) !== JSON.stringify(baseline.value));
const problem = computed(() => form.blueprint ? graphProblem(form.blueprint, form.teamReview, machine.value) : t('factory.editor.missing'));
const visibleProblem = computed(() => custom.value && !form.blueprint?.states.length ? '' : problem.value);
const orphan = computed(() => {
  const graph = form.blueprint;
  if (!graph) return;
  const old = baseline.value?.blueprint;
  const ignored = old && baseline.value ? unreachable(old, baseline.value.profile) : [];
  return unreachable(graph, form.profile).find(id => !ignored.includes(id));
});
const conflict = computed(() => form.blueprint && sharedReviewer(form.blueprint));
const changes = computed(() => {
  const before = baseline.value;
  if (!before) return [];
  const names = new Set<string>();
  const old = before.blueprint;
  const next = form.blueprint;
  if (next?.session !== old?.session) names.add(t('factory.flow.execution'));
  if (JSON.stringify(old?.['x-berth']) !== JSON.stringify(next?.['x-berth'])) names.add(t('factory.flow.allowSkip'));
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

function difference(before: unknown, after: unknown, path = ''): { path: string; old: string; next: string }[] {
  if (before === after) return [];
  if (before && after && typeof before === 'object' && typeof after === 'object') {
    const left = Object.fromEntries(Object.entries(before));
    const right = Object.fromEntries(Object.entries(after));
    const keys = new Set([...Object.keys(left), ...Object.keys(right)]);
    return [...keys].flatMap(k => difference(left[k], right[k], path ? path + '.' + k : k));
  }
  return [{ path, old: JSON.stringify(before) ?? '—', next: JSON.stringify(after) ?? '—' }];
}

function copy<T extends FactoryProjectConfig | DiscoveredBlueprint['blueprint']>(value: T): T {
  return JSON.parse(JSON.stringify(value));
}

function execution(value: 'single' | 'per-stage') {
  const graph = form.blueprint;
  if (!graph) return;
  if (value === 'per-stage') {
    const source = props.blueprints.find(b => !b.snapshot && b.profile === form.profile && b.blueprint.name === graph.name)?.blueprint;
    if (source) {
      graph['x-execution'] ??= source['x-execution'];
      for (const stage of graph.stages) {
        const original = source.stages.find(s => s.id === stage.id && s.report === stage.report);
        if (original?.['x-collector']) stage['x-collector'] ??= original['x-collector'];
      }
    }
    const first = graph.events.find(event => event.on === 'ticket.taken');
    if (first) first.to = entryState(graph, form.profile);
  }
  graph.session = value;
}

function chooseBlueprint(bp?: DiscoveredBlueprint) {
  form.blueprintPath = bp?.path ?? '';
  form.blueprint = bp?.blueprint && copy(bp.blueprint);
  if (form.blueprint?.['x-berth'] && (!bp?.revision || bp.revision !== form.revision)) {
    delete form.blueprint['x-berth'].allow_skip;
  }
  if (bp) form.profile = bp.profile === 'lite' ? 'lite' : 'full';
  if (bp?.snapshot && form.blueprint) form.blueprint.session ??= 'per-stage';
  else execution('per-stage');
}

function chooseProfile(profile: FactoryProjectConfig['profile']) {
  form.profile = profile;
  if (custom.value) return;
  chooseBlueprint(props.blueprints.find(bp => bp.profile === profile && !bp.snapshot));
}

const isJira = computed(() => form.tracker.trim().toLowerCase().startsWith('jira:'));
const showForge = computed(() => isJira.value || Boolean(form.forge.trim()));

function fillForm(row: FactoryRow) {
  mode.value = 'edit';
  form.projectVersion = row.projectVersion;
  form.tracker = formatTrackerSpec(row.binding) || row.detectedTracker || '';
  const boundForge = formatTrackerRef(row.binding?.forges?.[0]);
  form.forge = boundForge || (form.tracker.toLowerCase().startsWith('jira:') ? row.detectedTracker : '');
  form.label = row.binding?.label ?? 'factory-inbox';
  form.mirrorLabels = row.binding?.mirror?.labels ?? false;
  form.mirrorComments = row.binding?.mirror?.comments ?? false;
  form.revision = row.entry?.source.revision;
  if (form.revision) chooseBlueprint(props.blueprints.find(bp => bp.snapshot && bp.revision === form.revision));
  else chooseBlueprint(props.blueprints.find(bp => bp.profile === row.profile && !bp.snapshot));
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
    <div v-if="visible && editingRow" class="modes">
      <VButton v-if="installed" :disabled="dirty" size="small" :severity="mode === 'live' ? 'primary' : 'secondary'" :label="t('factory.control.monitor')" data-testid="factory-mode-live" @click="mode = 'live'; refresh()" />
      <VButton size="small" :severity="mode === 'edit' ? 'primary' : 'secondary'" :label="t('factory.flow.edit')" data-testid="factory-mode-edit" @click="mode = 'edit'" />
      <VButton size="small" :severity="mode === 'simulate' ? 'primary' : 'secondary'" :label="t('factory.flow.simulate')" :disabled="!!problem" data-testid="factory-mode-simulate" @click="mode = 'simulate'" />
    </div>
    <p v-if="installed && dirty" class="hint">{{ t('factory.flow.saveForLive') }}</p>
    <VMessage v-if="mode === 'live' && liveFailure" severity="error">{{ liveFailure }}</VMessage>
    <BlueprintEditor v-if="visible && editingRow" :key="editingRow.id" :blueprint="mode === 'live' ? baseline?.blueprint : form.blueprint" :profile="mode === 'live' && baseline ? baseline.profile : form.profile" :mode="mode" :revision="baseline?.revision" :items="liveItems" :live-error="!!liveFailure" :team-review="form.teamReview" :inert="busy" :library="library" @scratch="form.blueprint = blankBlueprint()">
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
        <VSelect :key="String(custom)" :model-value="custom ? null : form.blueprintPath" :placeholder="custom ? t('factory.flow.blank') : undefined" :options="blueprintOptions" option-label="label" option-value="value" data-testid="factory-config-blueprint" @update:model-value="chooseBlueprint(blueprints.find(bp => bp.path === $event))" />
      </label>
      <label v-if="form.blueprint" class="vr-form-field">
        <span>{{ t('factory.flow.execution') }}</span>
        <VSelect :model-value="form.blueprint.session ?? 'single'" :options="[{ value: 'per-stage', label: t('factory.flow.perStage') }, { value: 'single', label: t('factory.flow.single') }]" option-label="label" option-value="value" data-testid="factory-execution" @update:model-value="execution" />
      </label>
      <label v-if="form.blueprint?.session === 'per-stage'" class="check">
        <VCheckbox :model-value="!!form.blueprint['x-berth']?.allow_skip" binary input-id="factory-skip" @update:model-value="form.blueprint['x-berth'] = { ...form.blueprint['x-berth'], allow_skip: !!$event }" />
        <span>{{ t('factory.flow.allowSkip') }}</span>
      </label>
      <div v-else class="grid-two">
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
    <template v-if="mode === 'edit'">
    <VMessage v-if="visibleProblem || error" class="problem" severity="error">{{ visibleProblem || error }}</VMessage>
    <VMessage v-else-if="orphan" class="problem" severity="warn">{{ t('factory.editor.orphan', { name: orphan }) }}</VMessage>
    <VMessage v-else-if="conflict" class="problem" severity="warn">{{ t('factory.flow.conflict', { name: conflict }) }}</VMessage>
    <details v-if="changes.length && baseline" class="diff" data-testid="factory-diff">
      <summary>{{ t('factory.preview.draft') }} · {{ changes.join(', ') }}</summary>
      <div v-for="line in difference(baseline, form)" :key="line.path">
        <strong>{{ line.path }}</strong>
        <del>{{ line.old }}</del> → <ins>{{ line.next }}</ins>
      </div>
    </details>
    <DialogActions class="actions" :cancel-label="t('factory.control.cancel')" :confirm-label="t('factory.control.saveApply')" focus="none" :busy="busy" :disabled="!!problem || !editingRow || !form.tracker.trim() || (isJira && !form.forge.trim())" confirm-testid="factory-config-save" @cancel="!busy && emit('update:visible', false)" @confirm="submit" />
    </template>
  </VDialog>
</template>

<style scoped>
.modes { display: flex; flex-wrap: wrap; gap: var(--vr-space-2); padding-bottom: var(--vr-space-2); }
.diff { flex: none; overflow: auto; overflow-wrap: anywhere; max-height: 18dvh; font-size: var(--vr-font-size-xs); }
.diff summary { padding-block: var(--vr-space-2); cursor: pointer; }
.diff strong { display: block; }
.diff ins { color: var(--vr-status-live); }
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
