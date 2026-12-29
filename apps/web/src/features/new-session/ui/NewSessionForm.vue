<script setup lang="ts">
import { computed, onBeforeUnmount, shallowRef, useTemplateRef, watch } from 'vue';
import { VButton, VDialog, VEmptyState, VInputText, VMessage, VSelect, VSelectButton, VTag, useIsPhone } from '../../../shared/ui/kit';
import PhoneSheet from '../../../shared/ui/PhoneSheet.vue';
import DialogActions from '../../../shared/ui/DialogActions.vue';
import HarnessIcon from '../../../shared/ui/HarnessIcon.vue';
import PromptInputBox from '../../../shared/ui/PromptInputBox.vue';
import { ChevronDown, ChevronLeft, ChevronRight, ChevronUp, FolderPlus, SquareTerminal, X } from '../../../shared/ui/icons';
import { t } from '../../../shared/lib/i18n/i18n';
import { useSettings } from '../../../shared/config/settings/store';
import { onlyPrimaryPressed } from '../../../shared/lib/platform';
import { stripSpeechFillers } from '../../../shared/lib/speechFillers';
import { acpPrompt, createAcpAgent, createTerminal, entitySessionRef, openChannel, placeAgent, describeLaunchUnavailability, preferredProfileId, resolveLaunchChoice, resolveLaunchDefaults, resumeConversation, shortDefinitionVersion, startFromDefinition, type AcpAttachmentUpload, type SessionRef, useAction, useBerth, useLaunchChoices, useOpenWorkspace, PERSONAL_ACCESS, worktreesOfProject } from '../../../entities/session';
import { SUBSCRIPTION_FAMILIES, isNamedProfile, profileFamily, useLaunchProviders, type Provider } from '../../../shared/api/providers';
import { SubscriptionLimitChip } from '../../../entities/subscription-limits';
import { useSessionTarget } from '../model/sessionTarget';
import { useKindStates, type KindState } from '../model/kindStates';
import { useProjectConversations } from '../model/conversations';
import { dismissMovedPresets, movedPresets, withPromptFrame } from '../model/presets';
import { NO_DEFINITION, useDefinitionChoice, type DefinitionOption, type HarnessInfo } from '../model/definitionChoice';
import { usePaidBy } from '../model/paidBy';
import { ANY_WITH_LABELS, useWhere } from '../model/where';
import { creatingIn } from '../model/newSession';
import NewSessionTarget from './NewSessionTarget.vue';
import ContinueConversation from './ContinueConversation.vue';
import ChipField from './ChipField.vue';

const props = defineProps<{ worktree: string | null; projectLocked: boolean; prompt?: string; uploads?: AcpAttachmentUpload[]; autoStartProvider?: string }>();
const emit = defineEmits<{ close: []; created: [session: SessionRef] }>();
const location = useSessionTarget(props.worktree);
const continuing = shallowRef(false);
const pickedConversation = shallowRef<string | null>(null);
watch(location.project, () => {
  pickedConversation.value = null;
});
const conversations = useProjectConversations(location.project, continuing);
const chosenConversation = computed(() => conversations.choices.value.find((choice) => choice.key === pickedConversation.value && !choice.busy) ?? null);

type AcpKind = `acp:${string}`;
type Kind = AcpKind | 'terminal';
const ON_BEFORE_PROVIDERS_LOAD: { label: string; value: Kind }[] = [
  { label: 'Claude', value: 'acp:claude' },
  { label: 'Codex', value: 'acp:codex' },
  { label: 'Grok', value: 'acp:grok' },
  { label: 'Antigravity', value: 'acp:antigravity' },
];
const projectPath = computed(() => {
  const plan = location.plan.value;
  if (plan.kind === 'use') return plan.worktree.path;
  return location.project.value ? useBerth()?.entities.value.projects.get(location.project.value)?.repo_path ?? null : null;
});
const { providers, selectableProviders, loading: providersLoading, autoStartProvider } = useLaunchProviders(projectPath);
const kindStates = useKindStates();
type KindOption = { label: string; value: Kind; state: KindState | 'unavailable'; disabled: boolean; provider: Provider | null };
const KINDS = computed<KindOption[]>(() => {
  const enabled = selectableProviders.value;
  const ordered = enabled.filter(({ id }) => !isNamedProfile(id));
  for (const family of ['claude', ...SUBSCRIPTION_FAMILIES]) {
    const index = ordered.findIndex(({ id }) => id === family);
    ordered.splice(index < 0 ? ordered.length : index + 1, 0, ...enabled.filter(({ id }) => profileFamily(id) === family));
  }
  const agents: KindOption[] = providers.value.length
    ? ordered.map((provider) => {
        const state = kindStates.stateOf(provider);
        const family = profileFamily(provider.id);
        const label = family === 'claude' ? 'Claude Code' : ON_BEFORE_PROVIDERS_LOAD.find(({ value }) => value === `acp:${family}`)?.label;
        return { label: label ? `${label} · ${provider.name}` : provider.name, value: `acp:${provider.id}` as AcpKind, state, disabled: state !== 'ready', provider };
      })
    : ON_BEFORE_PROVIDERS_LOAD.map((option) => ({ ...option, state: providersLoading.value ? 'checking' : 'missing', disabled: true, provider: null }));
  return [...agents, { label: t('agents.newSession.terminal'), value: 'terminal', state: 'ready', disabled: false, provider: null }];
});

const acpProviderOf = (kind: Kind): string | null => (kind.startsWith('acp:') ? kind.slice('acp:'.length) : null);

function generatedName(kind: Kind): string {
  const id = acpProviderOf(kind) ?? kind;
  return numberedName(profileFamily(id) ?? id);
}

function numberedName(base: string): string {
  const taken = location.takenNames.value;
  let n = 1;
  while (taken.has(`${base}-${n}`)) n++;
  return `${base}-${n}`;
}

const phone = useIsPhone();
const dialogPt = computed(() => ({
  mask: { style: { background: 'var(--vr-overlay)' } },
  root: { style: { borderRadius: '14px', boxShadow: 'var(--vr-shadow-dialog)' } },
}));
const shellProps = computed(() =>
  phone.value
    ? {
        modelValue: !starting.value,
        class: 'new-session-sheet',
        label: t('agents.newSession.title'),
        title: t('agents.newSession.title'),
        closeTestid: 'new-session-close',
      }
    : {
        visible: !starting.value,
        modal: true,
        closable: false,
        'aria-label': t('agents.newSession.title'),
        style: { width: '720px', maxWidth: '95vw' },
        pt: dialogPt.value,
        draggable: false,
      },
);

const { values, loaded, launchSettingsReady, ioError } = useSettings();
const picked = shallowRef<Kind | null>(null);
const kind = computed<Kind>(() => picked.value ?? `acp:${preferredProfileId(values.value)}`);
const selectedLaunch = computed(() => resolveLaunchChoice(acpProviderOf(kind.value) ?? kind.value, providers.value, selectableProviders.value));
const unavailableMessage = computed(() => {
  if (kind.value === 'terminal') return '';
  if (!launchSettingsReady.value) return t(!loaded.value && !ioError.value ? 'agents.newSession.kindChecking' : 'agents.newSession.launchSettingsUnavailable');
  if (providersLoading.value) return t('agents.newSession.kindChecking');
  const result = selectedLaunch.value;
  if (result.mode === 'unavailable') return describeLaunchUnavailability(result);
  const state = kindStates.stateOf(result.provider);
  if (state === 'ready') return '';
  if (state === 'missing') return describeLaunchUnavailability({ mode: 'unavailable', name: result.provider.name, reason: 'missingExecutable' });
  return t(state === 'signedOut' ? 'agents.newSession.kindSignedOut' : state === 'checking' ? 'agents.newSession.kindChecking' : 'agents.newSession.kindUnverified');
});
const name = shallowRef(generatedName(kind.value));
const prompt = shallowRef(props.prompt ?? '');
const dictating = shallowRef(false);
defineSlots<{
  addProject?: (props: { workspaceId: string }) => unknown;
  dictation?: (props: {
    prompt: string;
    active: boolean;
    disabled: boolean;
    updatePrompt: (value: string) => void;
    updateActive: (value: boolean) => void;
    edit: () => void;
  }) => unknown;
}>();
const promptField = useTemplateRef<{ $el: HTMLTextAreaElement }>('promptField');
function focusPrompt() {
  const field = promptField.value?.$el;
  field?.focus();
  field?.setSelectionRange(field.value.length, field.value.length);
}
const before = shallowRef('');
const after = shallowRef('');
const action = useAction();
const started = shallowRef<{ text: string; session: SessionRef } | null>(null);
const berth = useBerth();
const daemonDown = computed(() => berth?.connection.value.state === 'offline');
const noProjects = computed(() => berth?.connection.value.state === 'connected' && !location.projects.value.length);
const openWorkspace = useOpenWorkspace();
const addWorkspaceId = computed(() => openWorkspace.value ?? berth?.tree.value[0]?.id);
watch(location.projects, ([first]) => {
  if (!location.project.value && first) location.project.value = first.id;
});
const expanded = shallowRef(false);
function harnessOf(harness: string): HarnessInfo {
  if (!providers.value.length) return { label: harness, block: null };
  const option = KINDS.value.find((item) => item.value === harness || item.value === `acp:${harness}`);
  if (!option) return { label: harness, block: t('agents.newSession.definitionHarnessOff', { harness }) };
  const label = option.provider?.name ?? option.label;
  if (option.state === 'missing') return { label, block: t('agents.newSession.definitionHarnessMissing', { name: label }) };
  if (option.state === 'signedOut') return { label, block: t('agents.newSession.definitionHarnessSignedOut', { name: label }) };
  if (option.state === 'checking' || option.state === 'unverified') return { label, block: t(option.state === 'checking' ? 'agents.newSession.kindChecking' : 'agents.newSession.kindUnverified') };
  return { label, block: null };
}
const definitions = useDefinitionChoice(location.project, harnessOf, () => !props.autoStartProvider);
const chosenDefinition = computed<DefinitionOption | null>(() => (continuing.value || props.autoStartProvider ? null : definitions.picked.value));
const summaryOf = (option: DefinitionOption) => {
  const definition = option.definition;
  return [
    { key: 'harness', label: t('agents.newSession.definitionHarness'), value: definition?.harness ? harnessOf(definition.harness).label : '', mono: false },
    { key: 'model', label: t('agents.newSession.model'), value: definition?.model ?? t('agents.newSession.defaultModel'), mono: !!definition?.model },
    { key: 'effort', label: t('agents.newSession.effort'), value: definition?.effort ?? t('agents.newSession.defaultEffort'), mono: !!definition?.effort },
    ...(definition?.setup ? [{ key: 'setup', label: t('agents.newSession.definitionBundle'), value: definition.setup, mono: true }] : []),
  ];
};
const accessWorktree = computed(() => {
  const plan = location.plan.value;
  if (plan.kind === 'use') return plan.worktree.id;
  const entities = berth?.entities.value;
  const project = location.project.value;
  return entities && project ? (worktreesOfProject(entities, project)[0]?.id ?? null) : null;
});
const paidBy = usePaidBy(accessWorktree);
const paidByShown = computed(() => paidBy.shown.value && !kinds.value.some((entry) => isNamedProfile(acpProviderOf(entry) ?? entry)) && kind.value !== 'terminal' && !continuing.value && !chosenDefinition.value);

const showPayer = computed(() => paidByShown.value && (expanded.value || !!paidBy.requested.value || paidBy.chosen.value !== PERSONAL_ACCESS));
const profileOptions = computed<KindOption[]>(() => {
  const options = KINDS.value.filter((option) => option.value !== 'terminal' || expanded.value || kind.value === 'terminal');
  if (options.some((option) => option.value === kind.value)) return options;
  const result = selectedLaunch.value;
  const provider = providers.value.find(({ id, acp }) => id === acpProviderOf(kind.value) && acp) ?? null;
  const label = result.mode === 'unavailable' ? result.name : result.provider.name;
  return [{ label, value: kind.value, state: providersLoading.value ? 'checking' : 'unavailable', disabled: true, provider }, ...options];
});

const defaultName = computed(() => (chosenDefinition.value?.definition ? numberedName(chosenDefinition.value.definition.name) : generatedName(kind.value)));

watch(defaultName, (next, previous) => {
  if (name.value.trim() === previous || !name.value.trim()) name.value = next;
});

const extras = shallowRef<Kind[]>([]);
const kinds = computed<Kind[]>(() => (kind.value === 'terminal' || continuing.value || chosenDefinition.value ? [kind.value] : [kind.value, ...extras.value.filter((extra) => extra !== kind.value)]));
const extraOptions = computed(() => KINDS.value.filter((option) => option.value !== 'terminal' && option.value !== kind.value && !option.disabled));
const many = computed(() => kinds.value.length > 1);
const blockedExtras = computed(() => kinds.value.slice(1).filter((value) => !KINDS.value.some((option) => option.value === value && !option.disabled)));
const hasAdvancedEdits = computed(() => !!(chosenDefinition.value || extras.value.length || before.value.trim() || after.value.trim() || location.setup.value.trim() || placing.value || paidBy.requested.value || (name.value.trim() && name.value.trim() !== defaultName.value)));

watch(
  kinds,
  (list) => {
    location.count.value = list.length;
  },
  { immediate: true },
);

function toggleExtra(value: Kind) {
  extras.value = extras.value.includes(value) ? extras.value.filter((extra) => extra !== value) : [...extras.value, value];
}

function pickKind(value: unknown): boolean {
  const next = KINDS.value.find((option) => option.value === value);
  if (!next || next.disabled) return false;
  if (name.value.trim() === defaultName.value || !name.value.trim()) name.value = generatedName(next.value);
  picked.value = next.value;
  return true;
}

const optional = (text: string | null) => text?.trim() || null;

function launchDefaults(target: Kind) {
  const kind = acpProviderOf(target) ?? target;
  const { knownEffortsFor } = useLaunchChoices(kind, profileFamily(kind));
  const { model, effort } = resolveLaunchDefaults({ mode: 'session', kind, settings: values.value }, { effortsForModel: knownEffortsFor });
  return { model, effort };
}

async function continueConversation(background: boolean) {
  const conversation = chosenConversation.value;
  if (!conversation) return;
  await action.run(async () => {
    const [worktree] = await location.resolve(['']);
    if (!worktree) return;
    const agent = await resumeConversation(conversation, worktree);
    if (background) startedInBackground(conversation.title, { Agent: agent }, 1);
    else emit('created', { Agent: agent });
  });
}

function startedInBackground(label: string, session: SessionRef, count: number) {
  started.value = { text: count > 1 ? t('agents.newSession.startedMany', { count }) : t('agents.newSession.started', { name: label }), session };
  prompt.value = '';
  if (!continuing.value) name.value = defaultName.value;
  pickedConversation.value = null;
  if (location.creating.value) location.fresh.value = '';
}

async function startDefinition(option: DefinitionOption, background: boolean) {
  await action.run(async () => {
    const [worktree] = await location.resolve(['']);
    if (!worktree) return;
    const sessionName = name.value.trim() || defaultName.value;
    const id = await startFromDefinition({ worktree, name: sessionName, definition: option.value, prompt: optional(stripSpeechFillers(prompt.value)), autoTitle: sessionName === defaultName.value });
    const created = entitySessionRef(id);
    if (!created) emit('close');
    else if (background) startedInBackground(sessionName, created, 1);
    else emit('created', created);
  });
}

const where = useWhere();
const whereShown = computed(() => where.shown.value && !isNamedProfile(acpProviderOf(kind.value) ?? kind.value) && !continuing.value && !chosenDefinition.value && kind.value !== 'terminal');
const placing = computed(() => whereShown.value && where.remote.value);
const placeBlocked = computed(() => placing.value && where.notice.value?.severity === 'error');
const placed = shallowRef<{ machine: string; channel: string | null } | null>(null);

async function place() {
  const plan = location.plan.value;
  const project = location.project.value;
  if (plan.kind === 'incomplete' || !project) return;
  await action.run(async () => {
    placed.value = await placeAgent({
      project,
      branch: plan.kind === 'use' ? plan.worktree.branch : plan.branch,
      base: plan.kind === 'create' ? plan.base : null,
      harness: acpProviderOf(kind.value) ?? kind.value,
      ...launchDefaults(kind.value),
      prompt: withPromptFrame({ before: before.value, after: after.value }, stripSpeechFillers(prompt.value)) ?? '',
      on: where.target(),
      isolation: where.placedIsolation.value,
    });
    prompt.value = '';
  });
}

async function submit(background = false, autoStartWorktree?: string) {
  if (!startable()) return;
  started.value = null;
  placed.value = null;
  if (continuing.value) return continueConversation(background);
  if (chosenDefinition.value) return startDefinition(chosenDefinition.value, background);
  if (placing.value) return place();
  const chosen = kinds.value;
  const defaults = chosen.map(generatedName);
  const names = chosen.length > 1 ? defaults : [name.value.trim() || defaults[0]];
  await action.run(async () => {
    const worktrees = autoStartWorktree ? [autoStartWorktree] : await location.resolve(chosen.length > 1 ? chosen : ['']);
    let first: SessionRef | null = null;
    for (const [index, chosenKind] of chosen.entries()) {
      const sessionName = names[index];
      const worktree = worktrees[index];
      if (!sessionName || !worktree) continue;
      const acpProvider = acpProviderOf(chosenKind);
      if (chosenKind !== 'terminal' && !acpProvider) continue;
      const startingPrompt = withPromptFrame({ before: before.value, after: after.value }, stripSpeechFillers(prompt.value));
      const uploads = acpProvider ? (props.uploads ?? []) : [];
      const id = acpProvider
        ? await createAcpAgent(worktree, sessionName, acpProvider, sessionName === defaults[index], {
          ...launchDefaults(chosenKind),
          startingPrompt: uploads.length ? null : startingPrompt,
          access: isNamedProfile(acpProvider) ? PERSONAL_ACCESS : paidByShown.value ? paidBy.requested.value : null,
        })
        : await createTerminal(worktree, sessionName);
      const created = entitySessionRef(id);
      if (uploads.length && created && 'Agent' in created) await acpPrompt(created.Agent, startingPrompt ?? '', uploads);
      first ??= created;
    }
    if (first && background) startedInBackground(names[0] ?? '', first, chosen.length);
    else if (first) emit('created', first);
    else emit('close');
  });
}

function startable(): boolean {
  if (dictating.value || blockedExtras.value.length) return false;
  if (!continuing.value && !chosenDefinition.value && (unavailableMessage.value || !KINDS.value.some((option) => option.value === kind.value && !option.disabled))) return false;
  return location.plan.value.kind !== 'incomplete' && !action.busy.value && (!continuing.value || !!chosenConversation.value) && !placeBlocked.value;
}

function onBranchEnter() {
  void submit();
}

function onFormKey(event: KeyboardEvent) {
  if (event.key !== 'Enter' || event.isComposing || !onlyPrimaryPressed(event)) return;
  event.preventDefault();
  void submit(true);
}

const starting = shallowRef(!!props.autoStartProvider);
if (props.autoStartProvider) {
  const request = creatingIn.value;
  const initialProject = location.project.value;
  const initialPath = projectPath.value;
  const sameProject = computed(() => creatingIn.value === request && location.project.value === initialProject && projectPath.value === initialPath);
  const expected = computed(() => {
    const provider = launchSettingsReady.value ? autoStartProvider(preferredProfileId(values.value)) : undefined;
    return provider?.id === request?.autoStartProvider ? provider : undefined;
  });
  const pending = computed(() => {
    const provider = expected.value;
    return sameProject.value && ((!loaded.value && !ioError.value) || providersLoading.value || (!!provider && kindStates.stateOf(provider) === 'checking'));
  });

  function finish() {
    if (request && creatingIn.value === request) creatingIn.value = { ...request, autoStartProvider: undefined };
    starting.value = false;
  }

  onBeforeUnmount(finish);
  watch(pending, async (waiting) => {
    if (waiting || !starting.value) return;
    try {
      const provider = expected.value;
      const plan = location.plan.value;
      if (sameProject.value && request && provider && kind.value === `acp:${provider.id}`
        && plan.kind === 'use' && plan.worktree.id === request.worktree) await submit(false, plan.worktree.id);
    } finally {
      finish();
    }
  }, { immediate: true });
}

function onVisible(visible: boolean) {
  if (!visible) emit('close');
}
</script>

<template>
  <component
    :is="phone ? PhoneSheet : VDialog"
    v-bind="shellProps"
    @update:visible="onVisible"
    @update:model-value="onVisible"
  >
    <template v-if="!phone" #header>
      <span class="p-dialog-title">{{ t('agents.newSession.title') }}</span>
      <VButton class="esc" size="small" outlined severity="secondary" label="Esc" :aria-label="t('common.close')" data-testid="new-session-close" @click="emit('close')" />
    </template>
    <VEmptyState v-if="noProjects" :icon="FolderPlus" :title="t('agents.newSession.noProjectsTitle')" :description="t('agents.newSession.noProjectsText')" data-testid="new-session-no-projects">
      <template v-if="addWorkspaceId" #action>
        <slot name="addProject" :workspace-id="addWorkspaceId" />
      </template>
    </VEmptyState>
    <form v-else class="form" data-testid="new-session-form" @submit.prevent="submit()" @keydown="onFormKey">
      <div class="body">
        <VMessage v-if="expanded && movedPresets" severity="info" data-testid="new-session-presets-moved">
          <span class="moved">
            <span>{{ t('agents.newSession.presetsMoved', { count: movedPresets }) }}</span>
            <VButton link size="small" :label="t('agents.newSession.dismiss')" data-testid="new-session-presets-moved-dismiss" @click="dismissMovedPresets" />
          </span>
        </VMessage>
        <ContinueConversation v-if="continuing" v-model="pickedConversation" :conversations="conversations" />
        <PromptInputBox
          v-else-if="kind !== 'terminal' || chosenDefinition"
          ref="promptField"
          v-model="prompt"
          variant="modal"
          :rows="2"
          auto-resize
          :autofocus="!phone"
          :aria-label="t('agents.newSession.prompt')"
          :placeholder="t('agents.newSession.promptPlaceholderPhone')"
          input-testid="new-session-prompt"
        >
          <template #after>
            <slot name="dictation" :prompt="prompt" :active="dictating" :disabled="action.busy.value"
              :update-prompt="(value: string) => { prompt = value; }" :update-active="(value: boolean) => { dictating = value; }" :edit="focusPrompt" />
          </template>
        </PromptInputBox>
        <NewSessionTarget :state="location" :project-locked="projectLocked" :resume="continuing" :advanced="expanded" @enter="onBranchEnter">
          <template #type>
            <ChipField v-if="!continuing && !chosenDefinition" :label="t('agents.newSession.agent')" data-testid="new-session-kind-field">
              <template #default="{ labelId, controlId }">
                <VSelect
                  :model-value="kind"
                  :options="profileOptions"
                  option-label="label"
                  option-value="value"
                  option-disabled="disabled"
                  class="chip new-session-hit-select"
                  :label-id="controlId"
                  :aria-labelledby="labelId"
                  data-testid="new-session-kind"
                  @update:model-value="(value) => pickKind(value)"
                >
                  <template #value>
                    <span class="vr-truncate selected-profile-label">{{ profileOptions.find((option) => option.value === kind)?.label }}</span>
                  </template>
                  <template #option="{ option }">
                    <span class="kind-option" :data-state="option.state" :data-testid="`new-session-kind-${option.value}`">
                      <span class="kind-label">
                        <SquareTerminal v-if="option.value === 'terminal'" class="kind-icon" :size="14" aria-hidden="true" />
                        <HarnessIcon v-else :harness="profileFamily(option.provider?.id ?? '') ?? option.provider?.id ?? acpProviderOf(option.value) ?? option.value" :size="14" aria-hidden="true" />
                        <span class="kind-name">{{ option.label }}</span>
                        <span v-if="option.value === 'terminal'" class="kind-sub vr-truncate">{{ t('agents.newSession.terminalHint') }}</span>
                      </span>
                      <span v-if="option.state === 'unavailable' && selectedLaunch.mode === 'unavailable'" class="kind-badge">{{ t(`agents.newSession.profileUnavailableReasons.${selectedLaunch.reason}`) }}</span>
                      <span v-else-if="option.state === 'missing'" class="kind-badge">{{ t('agents.newSession.kindMissing') }}</span>
                      <template v-else-if="option.state === 'signedOut'">
                        <span class="kind-badge">{{ t('agents.newSession.kindSignedOut') }}</span>
                        <VButton v-if="option.provider" link size="small" :label="t('agents.newSession.kindSignIn')" data-testid="new-session-kind-sign-in" @mousedown.stop @click.stop="kindStates.signIn(option.provider)" />
                      </template>
                      <span v-else-if="option.state === 'checking' || option.state === 'unverified'" class="kind-badge">{{ t(option.state === 'checking' ? 'agents.newSession.kindChecking' : 'agents.newSession.kindUnverified') }}</span>
                      <SubscriptionLimitChip v-else-if="option.state === 'ready' && option.provider && !placing" :provider="option.provider.id" placement="option" />
                    </span>
                  </template>
                </VSelect>
              </template>
            </ChipField>
          </template>
        </NewSessionTarget>
        <VMessage v-if="!continuing && !chosenDefinition && unavailableMessage" severity="warn" data-testid="new-session-selected-profile-unavailable">{{ unavailableMessage }}</VMessage>
        <SubscriptionLimitChip v-if="!continuing && !chosenDefinition && !placing && kind !== 'terminal' && !unavailableMessage"
          :provider="kind" :model="launchDefaults(kind).model ?? undefined" placement="selected" />
        <div class="basic-actions">
          <VButton class="chips-action" size="small" severity="secondary" type="button" icon-pos="right" :label="continuing ? t('agents.newSession.newTask') : t('agents.newSession.continueMode')" :aria-pressed="continuing" data-testid="new-session-continue" @click="continuing = !continuing">
            <template #icon><component :is="continuing ? ChevronLeft : ChevronRight" :size="14" aria-hidden="true" /></template>
          </VButton>
          <VButton v-if="!continuing" class="chips-action" size="small" severity="secondary" text type="button" icon-pos="right"
            :label="expanded ? t('agents.newSession.fewer') : t('agents.newSession.more')" :aria-expanded="expanded" :data-configured="hasAdvancedEdits || undefined" data-testid="new-session-more" @click="expanded = !expanded">
            <template #icon><component :is="expanded ? ChevronUp : ChevronDown" :size="14" aria-hidden="true" /></template>
          </VButton>
        </div>
        <p v-if="chosenDefinition && !expanded" class="started" data-testid="new-session-definition-active">{{ t('agents.newSession.definition') }}: {{ chosenDefinition.title }}</p>
        <div v-if="!continuing && (expanded || showPayer)" class="chips advanced-options" data-testid="new-session-options">
          <ChipField v-if="expanded" class="field-input" :label="t('agents.newSession.definition')" data-testid="new-session-definition-field">
            <template #default="{ labelId, controlId }">
              <VSelect
                :model-value="definitions.chosen.value ?? NO_DEFINITION"
                :options="definitions.groups.value"
                option-label="title"
                option-value="value"
                option-disabled="disabled"
                option-group-label="label"
                option-group-children="items"
                filter
                :filter-fields="['title', 'meta', 'scope']"
                :filter-placeholder="t('agents.newSession.definitionFilter')"
                class="chip definition-chip new-session-hit-select"
                :label-id="controlId"
                :aria-labelledby="labelId"
                data-testid="new-session-definition"
                @update:model-value="definitions.choose"
              >
                <template #value>
                  <span class="definition-value">
                    <span class="definition-label">{{ t('agents.newSession.definition') }}</span>
                    <span class="definition-name vr-truncate">{{ chosenDefinition?.title ?? t('agents.newSession.noDefinition') }}</span>
                  </span>
                </template>
                <template #optiongroup="{ option }">
                  <span v-if="option.label" class="definition-group">{{ option.label }}</span>
                </template>
                <template #option="{ option }">
                  <span class="definition-option" :data-disabled="option.disabled || undefined" :data-testid="`new-session-definition-${option.value || 'none'}`">
                    <span class="definition-text">
                      <span class="definition-title">{{ option.title }}</span>
                      <span v-if="option.meta" class="definition-meta vr-truncate" :class="{ mono: !!option.definition }">{{ option.meta }}</span>
                      <span v-if="option.reason" class="definition-reason">{{ option.reason }}</span>
                    </span>
                    <VTag v-if="option.scope" severity="secondary" class="definition-scope" :value="option.scope" />
                  </span>
                </template>
                <template v-if="definitions.empty.value" #footer>
                  <div class="definitions-empty" data-testid="new-session-definitions-empty">
                    <span class="definitions-empty-title">{{ t('agents.newSession.definitionsEmpty') }}</span>
                    <span>{{ t('agents.newSession.definitionsEmptyHow') }}</span>
                    <code class="definitions-empty-command">berth definitions apply &lt;file&gt;</code>
                  </div>
                </template>
              </VSelect>
            </template>
          </ChipField>
          <ChipField v-if="showPayer" class="field-input" :label="t('access.paidBy.label')" :fixed="paidBy.single.value" data-testid="new-session-paid-by-field">
            <template #default="{ labelId, controlId }">
              <span v-if="paidBy.single.value" :id="controlId" class="chip paid-by-text" data-testid="new-session-paid-by">
                <span class="definition-label">{{ t('access.paidBy.label') }}</span>
                <span class="definition-name vr-truncate">{{ paidBy.chosenTitle.value }}</span>
              </span>
              <VSelect
                v-else
                :model-value="paidBy.chosen.value"
                :options="paidBy.options.value"
                option-label="title"
                option-value="value"
                option-disabled="disabled"
                class="chip definition-chip new-session-hit-select"
                :label-id="controlId"
                :aria-labelledby="labelId"
                data-testid="new-session-paid-by"
                @update:model-value="paidBy.pick"
              >
                <template #value>
                  <span class="definition-value">
                    <span class="definition-label">{{ t('access.paidBy.label') }}</span>
                    <span class="definition-name vr-truncate">{{ paidBy.chosenTitle.value }}</span>
                  </span>
                </template>
                <template #option="{ option }">
                  <span class="definition-option" :data-disabled="option.disabled || undefined" :data-testid="`new-session-paid-by-${option.value}`">
                    <span class="definition-text">
                      <span class="definition-title">{{ option.title }}</span>
                      <span class="definition-meta vr-truncate">{{ option.meta }}</span>
                      <span v-if="option.reason" class="definition-reason">{{ option.reason }}</span>
                    </span>
                    <VTag v-if="option.isDefault" severity="secondary" class="definition-scope" :value="t('access.paidBy.workspaceDefault')" />
                  </span>
                </template>
              </VSelect>
            </template>
          </ChipField>
        </div>
        <div v-if="expanded && chosenDefinition" class="summary" data-testid="new-session-definition-summary">
          <div class="summary-head">
            <span class="summary-note">{{ t('agents.newSession.definitionReadOnly') }}</span>
            <VTag v-if="chosenDefinition.scope" severity="secondary" :value="chosenDefinition.scope" />
            <VTag v-if="chosenDefinition.definition?.version" severity="secondary" class="mono" :value="`${chosenDefinition.definition.name}@${shortDefinitionVersion(chosenDefinition.definition.version)}`" />
          </div>
          <dl class="summary-grid">
            <template v-for="row in summaryOf(chosenDefinition)" :key="row.key">
              <dt>{{ row.label }}</dt>
              <dd :class="{ mono: row.mono }">{{ row.value }}</dd>
            </template>
          </dl>
          <span class="summary-note">{{ t('agents.newSession.definitionChange') }}</span>
        </div>
        <div v-if="whereShown && (expanded || placing)" class="where" data-testid="new-session-where">
          <ChipField class="field-input" :label="t('agents.newSession.where.label')" data-testid="new-session-where-field">
            <template #default="{ labelId, controlId }">
              <VSelect v-model="where.chosen.value" :options="where.options.value" option-label="label" option-value="value" class="chip new-session-hit-select" :label-id="controlId" :aria-labelledby="labelId" data-testid="new-session-where-machine" />
            </template>
          </ChipField>
          <VInputText v-if="placing && where.chosen.value === ANY_WITH_LABELS" v-model="where.labels.value" class="mono" :aria-label="t('agents.newSession.where.labels')" placeholder="os:linux, gpu" data-testid="new-session-where-labels" />
          <VSelectButton v-if="placing && !where.sandbox.value" v-model="where.isolation.value" :options="where.isolations.value" :label="t('agents.newSession.where.isolation')" data-testid="new-session-where-isolation" />
        </div>
        <VMessage v-if="placing && where.notice.value" :severity="where.notice.value.severity" data-testid="new-session-where-notice">{{ where.notice.value.text }}</VMessage>
        <label v-if="expanded && location.plan.value.kind === 'create'" class="row">
          <span class="row-label vr-truncate">{{ t('agents.newSession.setupCommand') }}</span>
          <VInputText v-model="location.setup.value" :placeholder="t('agents.newSession.setupPlaceholder')" class="row-input mono" data-testid="new-session-setup" />
        </label>
        <VMessage v-if="blockedExtras.length" severity="warn">
          {{ t('agents.newSession.extrasUnavailable') }}
          <VButton type="button" size="small" severity="secondary" :label="t('agents.newSession.removeUnavailableExtras')" @click="extras = extras.filter(value => !blockedExtras.includes(value))" />
        </VMessage>
        <div v-if="expanded && kind !== 'terminal' && !continuing && !chosenDefinition" class="extras" data-testid="new-session-extras">
          <span class="extras-label">{{ t('agents.newSession.alsoStart') }}</span>
          <VButton
            v-for="option in extraOptions"
            :key="option.value"
            :label="option.label"
            size="small"
            :outlined="!extras.includes(option.value)"
            :aria-pressed="extras.includes(option.value)"
            :data-testid="`new-session-extra-${option.value}`"
            @click="toggleExtra(option.value)"
          />
        </div>
        <label v-if="expanded && !many && !continuing" class="name">
          <span>{{ t('agents.newSession.name') }}</span>
          <VInputText v-model="name" class="vr-outline-field" :placeholder="defaultName" data-testid="new-session-name" />
        </label>
        <div v-if="expanded && kind !== 'terminal' && !continuing && !chosenDefinition" class="pair">
          <label class="vr-form-field field">
            <span>{{ t('agents.newSession.before') }}</span>
            <VInputText v-model="before" data-testid="new-session-before" />
          </label>
          <label class="vr-form-field field">
            <span>{{ t('agents.newSession.after') }}</span>
            <VInputText v-model="after" data-testid="new-session-after" />
          </label>
        </div>
      </div>
      <VMessage v-if="daemonDown" severity="error" data-testid="new-session-daemon-down">{{ t('agents.notices.offline') }}</VMessage>
      <VMessage v-else-if="action.error.value" severity="error" data-testid="new-session-error">{{ action.error.value }}</VMessage>
      <p v-if="placed" class="started" role="status" data-testid="new-session-placed">
        <span>{{ t('agents.newSession.where.placed', { machine: placed.machine }) }}</span>
        <VButton v-if="placed.channel" link size="small" :label="t('agents.newSession.where.openChannel')" data-testid="new-session-placed-open" @click="openChannel(placed.channel); emit('close')" />
      </p>
      <p v-if="started" class="started" role="status" data-testid="new-session-started">
        <span>{{ started.text }}</span>
        <VButton link size="small" :label="t('agents.newSession.startedOpen')" data-testid="new-session-started-open" @click="emit('created', started.session)" />
      </p>
      <div class="footer">
        <span class="spacer vr-wide-only" />
        <DialogActions
          class="actions"
          submit
          focus="none"
          :confirm-label="continuing ? t('agents.newSession.continueStart') : many ? t('agents.newSession.startMany', { count: kinds.length }) : t('common.create')"
          :busy="action.busy.value"
          :disabled="!startable()"
          cancel-testid="new-session-cancel"
          confirm-testid="new-session-submit"
          @cancel="emit('close')"
        />
      </div>
    </form>
  </component>
</template>

<style scoped>
.selected-profile-label { display: block; min-width: 0; max-width: 100%; }

.where {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
}

.form {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
}

.body {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
}

.chips {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
}

.basic-actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--vr-space-2);
}

.chips-action[data-configured=true]::before {
  width: 5px;
  height: 5px;
  border-radius: 50%;
  background: var(--vr-color-focus);
  content: '';
}

.advanced-options {
  padding-top: var(--vr-space-2);
  border-top: 1px solid var(--vr-color-border);
}

.chips-action {
  white-space: nowrap;
}

.esc {
  margin-left: auto;
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-2xs);
}

.esc:hover {
  color: var(--vr-color-text);
}

.row {
  display: flex;
  align-items: center;
  gap: 10px;
}

.row-label {
  width: 7.5rem;
  flex: none;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.row-input {
  flex: 1;
  min-width: 0;
}

.mono {
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-label);
}

.started {
  display: flex;
  align-items: center;
  gap: var(--vr-space-3);
  margin: 0;
  font-size: var(--vr-font-size-label);
  color: var(--vr-color-text-muted);
}

.kind-option {
  display: flex;
  align-items: center;
  gap: var(--vr-space-3);
  width: 100%;
  min-width: 12rem;
}

.kind-option[data-state='ready'] {
  flex-wrap: wrap;
  row-gap: var(--vr-space-1);
}

.kind-option[data-state='ready'] .kind-label {
  min-width: 8rem;
}

.kind-option:has([data-grouped='true']) {
  flex-direction: column;
  align-items: stretch;
  gap: var(--vr-space-1);
}

.kind-option[data-state='signedOut'] {
  opacity: 0.75;
}

.kind-option[data-state='missing'],
.kind-option[data-state='unavailable'] {
  opacity: 0.55;
}

.kind-option[data-state='unavailable'] {
  flex-direction: column;
  align-items: stretch;
  gap: var(--vr-space-1);
}

.kind-option[data-state='unavailable'] .kind-badge {
  white-space: normal;
  overflow-wrap: anywhere;
}

.kind-label {
  display: flex;
  flex: 1;
  align-items: center;
  gap: var(--vr-space-2);
  min-width: 0;
}

.kind-icon {
  flex: none;
  color: var(--vr-color-text-muted);
}

.kind-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.kind-sub {
  flex: 1;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.kind-badge {
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
  white-space: nowrap;
}

.chip {
  min-width: 0;
}

.pair {
  display: flex;
  gap: var(--vr-space-3);
}

.extras {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.extras-label {
  margin-right: 4px;
}

.moved {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-2);
}

.definition-value {
  display: inline-flex;
  gap: 6px;
  min-width: 0;
}

.definition-label {
  color: var(--vr-color-text-muted);
}

.paid-by-text {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 0 var(--vr-space-2);
  font-size: var(--vr-font-size-sm);
}

.definition-group {
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.definition-option {
  display: flex;
  align-items: center;
  gap: 10px;
  width: 100%;
  min-width: 18rem;
  max-width: 26rem;
}

.definition-text {
  display: flex;
  flex: 1;
  flex-direction: column;
  min-width: 0;
}

.definition-option[data-disabled] .definition-title,
.definition-option[data-disabled] .definition-meta {
  opacity: 0.55;
}

.definition-title {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.definition-meta,
.definition-reason {
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.definition-reason {
  white-space: normal;
}

.definition-scope {
  flex: none;
}

.definitions-empty {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding: 8px 12px 10px;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.definitions-empty-title {
  font-weight: 500;
  color: var(--vr-color-text);
}

.definitions-empty-command {
  align-self: flex-start;
  padding: 4px 8px;
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-md);
  background: var(--vr-color-surface-sunken);
  font-family: var(--vr-font-mono);
  color: var(--vr-color-text);
}

.summary {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
  padding: 10px;
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-md);
  background: var(--vr-color-surface-sunken);
}

.summary-head {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-2);
}

.summary-head .summary-note {
  flex: 1;
}

.summary-note {
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.summary-grid {
  display: grid;
  grid-template-columns: 110px minmax(0, 1fr);
  gap: 4px 12px;
  margin: 0;
  font-size: var(--vr-font-size-xs);
}

.summary-grid dt {
  color: var(--vr-color-text-muted);
}

.summary-grid dd {
  margin: 0;
  overflow-wrap: anywhere;
}

.field {
  flex: 1;
}

.footer {
  display: flex;
  align-items: center;
  gap: 10px;
  padding-top: var(--vr-space-2);
  border-top: 1px solid var(--vr-color-border);
}

.name {
  display: flex;
  align-items: center;
  gap: 10px;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.name :deep(input) {
  width: 150px;
}

.spacer {
  flex: 1;
}

.actions {
  width: auto;
}

.close {
  margin-left: auto;
}

:global(.phone-sheet.new-session-sheet .p-dialog-content) {
  overflow: hidden;
}

:root[data-vr-viewport='phone'] .form {
  --vr-size-row-touch: calc(var(--vr-size-touch) + var(--vr-space-1));
  --vr-size-control: var(--vr-size-row-touch);
  flex: 1 1 auto;
  min-height: 0;
}

:root[data-vr-viewport='phone'] .body {
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
  margin-right: 0;
  padding-bottom: var(--vr-space-4);
  scroll-padding-block: var(--vr-space-8);
}

:root[data-vr-viewport='phone'] .body > * {
  flex: none;
}

:root[data-vr-viewport='phone'] .chips {
  display: grid;
  grid-template-columns: 1fr 1fr;
}

:root[data-vr-viewport='phone'] .field-input {
  grid-column: 1 / -1;
}

:root[data-vr-viewport='phone'] .chip {
  height: auto;
  min-height: var(--vr-size-row-touch);
}

:root[data-vr-viewport='phone'] .chips-action {
  min-height: var(--vr-size-row-touch);
  padding: 0 var(--vr-space-3);
}

:root[data-vr-viewport='phone'] .row,
:root[data-vr-viewport='phone'] .pair {
  flex-direction: column;
  align-items: stretch;
  gap: var(--vr-space-1);
}

:root[data-vr-viewport='phone'] .row-label {
  width: auto;
}

:root[data-vr-viewport='phone'] .footer {
  flex: none;
  flex-wrap: wrap;
  padding-bottom: var(--vr-space-2);
}

:root[data-vr-viewport='phone'] .name {
  flex: 1 0 100%;
  flex-direction: column;
  align-items: stretch;
  gap: var(--vr-space-1);
}

:root[data-vr-viewport='phone'] .name :deep(input) {
  width: 100%;
}

:root[data-vr-viewport='phone'] .actions {
  flex: 1 0 100%;
}

:root[data-vr-viewport='phone'] .actions :deep(.action) {
  flex: 1 1 0;
  min-height: var(--vr-size-row-touch);
  border-radius: var(--vr-radius-lg);
}

:root[data-vr-viewport='phone'] .actions :deep(.action[type='submit']) {
  flex-grow: 1.4;
}

:root[data-vr-viewport='phone'] .actions :deep(.action:not([type='submit'])) {
  background: var(--vr-color-surface-muted);
}

@media (pointer: coarse) {
  .basic-actions > .chips-action.p-button,
  .footer :deep(.action.p-button) {
    overflow: visible;
  }

  .basic-actions > .chips-action.p-button::after,
  .footer :deep(.action.p-button::after),
  .form :deep(.new-session-hit-select::after) {
    position: absolute;
    inset: -2px 0;
    content: '';
  }

  .form :deep(.new-session-hit-select::after) {
    inset-block: -3px;
  }
}

</style>
