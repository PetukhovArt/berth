<script setup lang="ts">
import { computed, shallowRef, watch } from 'vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { VButton, VInputText } from '../../../shared/ui/kit';
import { profileFamily } from '../../../shared/api/providers';
import { acpSessionState, setConfigOption, useBerth, type AcpConfigOption } from '../model/berth';
import { isOrchestratorModel, rememberLaunchChoices, rememberOrchestratorOption, useLaunchChoices } from '../model/launchChoices';
import ModelEffortPicker from './ModelEffortPicker.vue';

const props = defineProps<{
  harness: string;
  model?: string | null;
  effort?: string | null;
  triggerTestid: string;
  profileLabel?: string;
}>();
const emit = defineEmits<{ change: [values: { model: string; effort: string }] }>();
const berth = useBerth();
const choices = useLaunchChoices(() => props.harness, () => props.profileLabel === undefined ? null : profileFamily(props.harness));

function matchingAgents() {
  const agents = [...(berth?.entities.value.agents.values() ?? [])];
  const matching = agents.filter((agent) => agent.acp_provider === props.harness || agent.kind === props.harness);
  const score = (agent: (typeof matching)[number]) =>
    agent.status === 'running' || agent.status === 'needs_feedback' ? 0 : agent.status === 'finished' ? 1 : 2;
  return matching.sort((a, b) => score(a) - score(b));
}

const hasOrchestratorModels = computed(() => choices.models.value.some((entry) => isOrchestratorModel(entry.value, entry.label)));

async function hydrateOrchestrator() {
  if (!hasOrchestratorModels.value) return;
  for (const agent of matchingAgents()) {
    try {
      const state = await acpSessionState(agent.id);
      if (state.options.some((opt) => opt.id === 'orchestrator_planner' || opt.id === 'orchestrator_executor')) {
        rememberLaunchChoices(agent.acp_provider || props.harness, state.options, agent);
        return;
      }
    } catch {
      continue;
    }
  }
}

watch(() => [props.harness, hasOrchestratorModels.value, matchingAgents().length] as const, () => {
  void hydrateOrchestrator();
}, { immediate: true });

const orchestratorPlannerOption = computed<AcpConfigOption | undefined>(() => choices.orchestratorPlannerOption.value as AcpConfigOption | undefined);
const orchestratorExecutorOption = computed<AcpConfigOption | undefined>(() => choices.orchestratorExecutorOption.value as AcpConfigOption | undefined);

async function pickOption(id: string, value: string) {
  rememberOrchestratorOption(props.harness, id, value);
  for (const agent of matchingAgents()) {
    try {
      await setConfigOption(agent.id, id, value);
      return;
    } catch {
      continue;
    }
  }
  void hydrateOrchestrator();
}
const selectedModel = computed(() => props.model?.trim() ?? '');
const selectedEffort = computed(() => {
  const value = props.effort?.trim() ?? '';
  return value.toLowerCase() === 'xhigh'
    ? choices.effortsFor(selectedModel.value || null).find(effort => effort.toLowerCase() === 'xhigh') ?? value
    : value;
});
const cliDefault = (value: string | null) => value
  ? t('agents.launchChoice.cliDefaultIs', { value })
  : t('agents.launchChoice.cliDefault');
const inheritedModel = computed(() => choices.defaultModel.value
  ? t('agents.launchChoice.modelInherits', { value: choices.defaultModel.value })
  : t('agents.launchChoice.default'));
const defaultEffort = computed(() => props.profileLabel === undefined
  ? cliDefault(choices.defaultEffortFor(selectedModel.value || null))
  : t('agents.launchChoice.default'));
const profileModel = computed(() => selectedModel.value
  ? choices.models.value.find(({ value }) => value === selectedModel.value)?.label ?? selectedModel.value
  : inheritedModel.value);
const selectedModelHasEfforts = computed(() => !selectedModel.value || !isOrchestratorModel(selectedModel.value, choices.models.value.find(({ value }) => value === selectedModel.value)?.label));
const profileEffort = computed(() => {
  if (!selectedModelHasEfforts.value) return '';
  const value = selectedEffort.value || choices.defaultEffortFor(selectedModel.value || null);
  return value ? value.toLowerCase() === 'xhigh' ? 'xHigh' : value.charAt(0).toUpperCase() + value.slice(1) : t('agents.launchChoice.default');
});
const profilePair = computed(() => profileEffort.value ? `${profileModel.value} · ${profileEffort.value}` : profileModel.value);
const profileTitle = computed(() => props.profileLabel === undefined ? undefined : `${props.profileLabel} · ${profilePair.value}`);
const effortLabel = (value: string) => value.toLowerCase() === 'xhigh' ? 'xHigh' : value;

function effortsFor(model: string) {
  const chosenLabel = model ? choices.models.value.find(({ value }) => value === model)?.label : undefined;
  if (model && isOrchestratorModel(model, chosenLabel)) {
    const known = choices.knownEffortsFor(model);
    if (!known?.length) return [];
  }
  const values = choices.effortsFor(model || null);
  const current = selectedEffort.value;
  return ['', ...values, ...(model === selectedModel.value && current && !values.includes(current) ? [current] : [])];
}

const modelOption = computed(() => {
  const configured = selectedModel.value;
  const models = choices.models.value;
  const entries = [
    { value: '', label: props.profileLabel === undefined ? cliDefault(choices.defaultModel.value) : inheritedModel.value },
    ...models,
    ...(configured && !models.some(entry => entry.value === configured) ? [{ value: configured, label: configured }] : []),
  ];
  return {
    name: props.profileLabel ?? t('chat.quick.inferenceSettings'),
    current: configured,
    choices: entries.map(entry => ({ value: entry.value, name: entry.label, description: null, efforts: effortsFor(entry.value) })),
    applies: 'now' as const,
  };
});
const effortOption = computed(() => ({
  current: selectedModelHasEfforts.value ? selectedEffort.value : '',
  choices: effortsFor(selectedModel.value).map(value => ({ value, name: value ? effortLabel(value) : defaultEffort.value, description: null })),
}));
function pick(model: string, effort?: string) {
  const chosenLabel = model ? choices.models.value.find(({ value }) => value === model)?.label : undefined;
  if (model && isOrchestratorModel(model, chosenLabel) && !choices.knownEffortsFor(model)?.length) {
    emit('change', { model, effort: '' });
    return;
  }
  const known = choices.knownEffortsFor(model || null);
  const previous = selectedEffort.value;
  emit('change', { model, effort: effort ?? (!known || known.includes(previous) ? previous : '') });
}

const custom = shallowRef<{ model: string; effort: string } | null>(null);
function edit() {
  custom.value = { model: selectedModel.value, effort: selectedEffort.value };
}
function saveCustom(close: () => void) {
  if (!custom.value) return;
  const model = custom.value.model.trim();
  const effort = custom.value.effort.trim();
  emit('change', { model, effort });
  custom.value = null;
  close();
}
</script>

<template>
  <div class="launch-picker" :class="{ profile: profileLabel !== undefined }">
    <ModelEffortPicker launch :trigger-testid="triggerTestid" :model-option="modelOption" :effort-option="effortOption"
      :orchestrator-planner-option="orchestratorPlannerOption" :orchestrator-executor-option="orchestratorExecutorOption"
      :provider="harness" :provider-label="profileLabel" :trigger-title="profileTitle"
      @pick-model-effort="pick" @pick-effort="pick(selectedModel, $event)" @pick-option="pickOption">
      <template v-if="profileLabel !== undefined" #trigger-label>
        <span class="profile-trigger-name">{{ profileLabel }}</span>
        <span class="profile-trigger-pair">
          <span class="profile-trigger-model">{{ profileModel }}</span>
          <span v-if="profileEffort" class="profile-trigger-effort">· {{ profileEffort }}</span>
        </span>
      </template>
      <template v-if="profileLabel === undefined" #custom="{ close }">
        <div class="custom-values" @vue:mounted="custom = null" @keydown.left.stop @keydown.right.stop @keydown.up.stop @keydown.down.stop @keydown.enter.stop>
          <VButton v-if="!custom" type="button" size="small" text :label="t('agents.launchChoice.customValues')" data-testid="picker-custom" @click="edit" />
          <template v-else>
            <label>{{ t('agents.launchChoice.model') }}<VInputText :model-value="custom.model" :placeholder="cliDefault(choices.defaultModel.value)"
              data-testid="picker-custom-model" @update:model-value="custom = { model: $event ?? '', effort: custom?.effort ?? '' }" @keydown.enter.prevent="saveCustom(close)" /></label>
            <label>{{ t('agents.launchChoice.effort') }}<VInputText :model-value="custom.effort" :placeholder="defaultEffort"
              data-testid="picker-custom-effort" @update:model-value="custom = { model: custom?.model ?? '', effort: $event ?? '' }" @keydown.enter.prevent="saveCustom(close)" /></label>
            <VButton type="button" size="small" :label="t('common.save')" data-testid="picker-save-custom" @click="saveCustom(close)" />
          </template>
        </div>
      </template>
    </ModelEffortPicker>
  </div>
</template>

<style scoped>
.launch-picker { min-width: 0; max-width: 100%; }
.profile-trigger-name { flex: 0 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; font-weight: 600; }
.profile-trigger-pair { display: grid; grid-template-columns: minmax(6ch, 1fr) max-content; flex: 1 1 0; gap: var(--vr-space-1); min-width: min-content; overflow: hidden; color: var(--vr-color-text-muted); margin-inline-start: var(--vr-space-1); }
.profile-trigger-model { min-width: 0; overflow: hidden; text-overflow: ellipsis; }
.profile-trigger-effort { flex: none; }
.custom-values { display: grid; gap: var(--vr-space-2); padding: var(--vr-space-2); border-top: 1px solid var(--vr-color-border); }
.custom-values label { display: grid; gap: var(--vr-space-1); min-width: 0; font-size: var(--vr-font-size-note); }
.custom-values > button { justify-self: start; }
@media (pointer: coarse) {
  .launch-picker.profile :deep(.model-trigger) { height: auto; padding-block: var(--vr-space-1); }
  .launch-picker.profile :deep(.trigger-label) { flex-direction: column; align-items: flex-start; gap: 0; }
  .profile-trigger-name { flex: none; min-width: 0; max-width: 100%; text-align: start; white-space: normal; overflow-wrap: anywhere; }
  .profile-trigger-pair { display: flex; flex: 0 1 auto; min-width: 0; max-width: 100%; margin-inline-start: 0; }
  .custom-values :is(button, input) { min-height: 44px; }
}
</style>
