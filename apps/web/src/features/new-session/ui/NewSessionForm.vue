<script setup lang="ts">
import { isDesktop } from '../../../bridge';
import { computed, onMounted, shallowRef, watch } from 'vue';
import { VButton, VDialog, VInputText, VMessage, VSelect, VSelectButton, VTag, VTextarea, useIsPhone } from '../../../shared/ui/kit';
import DialogActions from '../../../shared/ui/DialogActions.vue';
import HarnessIcon from '../../../shared/ui/HarnessIcon.vue';
import { ChevronDown, ChevronLeft, ChevronRight, ChevronUp, SquareTerminal, X } from '../../../shared/ui/icons';
import { t } from '../../../shared/lib/i18n/i18n';
import { useSettings } from '../../../shared/config/settings/store';
import { chordJoiner, modifierGlyphs, onlyPrimaryPressed, primaryModifier, primaryPressed } from '../../../shared/lib/platform';
import { stripSpeechFillers } from '../../../shared/lib/speechFillers';
import { acpPrompt, createAcpAgent, createAgent, createTerminal, entitySessionRef, openChannel, placeAgent, resolveLaunchChoice, resumeConversation, shortDefinitionVersion, startFromDefinition, type AcpAttachmentUpload, type AgentKind, type SessionRef, useAction, useBerth, useLaunchChoices, LaunchChoiceSelect, worktreesOfProject } from '../../../entities/session';
import { SUBSCRIPTION_FAMILIES, isNamedProfile, isOfferedProvider, profileFamily, profileMatchesOrigin, useClaudeProjectOrigin, useProviders, type Provider } from '../../../shared/api/providers';
import { useSessionTarget } from '../model/sessionTarget';
import { prefetchSubscriptionLimits, SubscriptionLimitChip } from '../../../entities/subscription-limits';
import { useKindStates, type KindState } from '../model/kindStates';
import { useProjectConversations } from '../model/conversations';
import { dismissMovedPresets, movedPresets, withPromptFrame } from '../model/presets';
import { NO_DEFINITION, useDefinitionChoice, type DefinitionOption, type HarnessInfo } from '../model/definitionChoice';
import { usePaidBy } from '../model/paidBy';
import { ANY_WITH_LABELS, useWhere } from '../model/where';
import NewSessionTarget from './NewSessionTarget.vue';
import ContinueConversation from './ContinueConversation.vue';
import ChipField from './ChipField.vue';

const props = defineProps<{ worktree: string | null; projectLocked: boolean; prompt?: string; uploads?: AcpAttachmentUpload[]; autoStart?: boolean }>();
const emit = defineEmits<{ close: []; created: [session: SessionRef] }>();
const location = useSessionTarget(props.worktree);
const continuing = shallowRef(false);
const pickedConversation = shallowRef<string | null>(null);
const conversations = useProjectConversations(location.project, continuing);
const chosenConversation = computed(() => conversations.choices.value.find((choice) => choice.key === pickedConversation.value && !choice.busy) ?? null);

type AcpKind = `acp:${string}`;
type Kind = Exclude<AgentKind, 'acp' | 'cursor' | 'opencode'> | AcpKind | 'terminal';
const ON_BEFORE_PROVIDERS_LOAD: { label: string; value: Kind }[] = [
  { label: 'Claude', value: 'claude' },
  { label: 'Codex', value: 'codex' },
  { label: 'Grok', value: 'grok' },
  { label: 'Antigravity', value: 'antigravity' },
];
const providers = useProviders();
const kindStates = useKindStates();
prefetchSubscriptionLimits();
const projectOrigin = useClaudeProjectOrigin(computed(() => location.project.value ? useBerth()?.entities.value.projects.get(location.project.value)?.repo_path ?? null : null));
type KindOption = { label: string; value: Kind; state: KindState; disabled: boolean; provider: Provider | null };
const KINDS = computed<KindOption[]>(() => {
  const enabled = providers.value.filter((provider) => provider.acp && provider.enabled && !provider.archived && isOfferedProvider(provider) && (isDesktop || !isNamedProfile(provider.id)) && profileMatchesOrigin(provider, projectOrigin.value));
  const ordered = enabled.filter(({ id }) => !isNamedProfile(id));
  for (const family of ['claude', ...SUBSCRIPTION_FAMILIES]) {
    const index = ordered.findIndex(({ id }) => id === family);
    ordered.splice(index < 0 ? ordered.length : index + 1, 0, ...enabled.filter(({ id }) => profileFamily(id) === family));
  }
  const agents: KindOption[] = providers.value.length
    ? ordered.map((provider) => {
        const state = kindStates.stateOf(provider);
        const family = profileFamily(provider.id);
        const label = family === 'claude' ? 'Claude Code' : ON_BEFORE_PROVIDERS_LOAD.find(({ value }) => value === family)?.label;
        return { label: label ? `${label} · ${provider.name}` : provider.name, value: `acp:${provider.id}` as AcpKind, state, disabled: state !== 'ready', provider };
      })
    : ON_BEFORE_PROVIDERS_LOAD.map((option) => ({ ...option, state: 'ready' as const, disabled: false, provider: null }));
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
const dialogPt = computed(() =>
  phone.value
    ? { mask: { style: { background: 'var(--vr-overlay)' } }, root: { style: { boxShadow: 'none' } }, content: { style: { display: 'flex', flexDirection: 'column', overflow: 'hidden' } } }
    : { mask: { style: { background: 'var(--vr-overlay)', alignItems: 'flex-start', paddingTop: '12vh' } }, root: { style: { borderRadius: '14px', boxShadow: 'var(--vr-shadow-dialog)' } } },
);

const { values } = useSettings();
const defaultKind = computed<Kind>(() => {
  const chosen = values.value['sessions.default_kind'];
  if (!providers.value.length) return ON_BEFORE_PROVIDERS_LOAD.find((option) => option.value === chosen)?.value ?? 'claude';
  const resolved = resolveLaunchChoice(chosen, providers.value);
  const preferred: Kind = resolved.mode === 'chat' ? `acp:${resolved.provider.id}` : (resolved.nativeKind as Kind);
  const usable = KINDS.value.find((option) => option.value === preferred && !option.disabled) ?? KINDS.value.find((option) => option.value === 'acp:claude' && !option.disabled) ?? KINDS.value.find((option) => option.value !== 'terminal' && !option.disabled);
  return usable?.value ?? preferred;
});
const picked = shallowRef<Kind | null>(null);
const kind = computed<Kind>(() => {
  const selected = picked.value;
  if (!selected) return defaultKind.value;
  if (selected !== 'terminal' && !acpProviderOf(selected) && providers.value.length) return `acp:${selected}`;
  return selected;
});
const previouslyPickedUnavailable = computed(() => picked.value != null && !KINDS.value.some(option => option.value === kind.value && !option.disabled));
const name = shallowRef(generatedName(kind.value));
const harness = computed(() => acpProviderOf(kind.value) ?? kind.value);
const model = shallowRef<string | null>(null);
const effort = shallowRef<string | null>(null);
const prompt = shallowRef(props.prompt ?? '');
const before = shallowRef('');
const after = shallowRef('');
const action = useAction();
const started = shallowRef<{ text: string; session: SessionRef } | null>(null);
const berth = useBerth();
const daemonDown = computed(() => berth?.connection.value.state === 'offline');
const noProjects = computed(() => berth?.connection.value.state === 'connected' && !location.projects.value.length);
const expanded = shallowRef(false);
const backgroundKey = `${modifierGlyphs[primaryModifier]}${chordJoiner}Enter`;
const takesLaunchOptions = (value: Kind) => value !== 'terminal' && (acpProviderOf(value) === null || !!providers.value.find((provider) => provider.acp && (provider.on_by_default || isNamedProfile(provider.id)) && `acp:${provider.id}` === value));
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
const definitions = useDefinitionChoice(location.project, harnessOf);
const chosenDefinition = computed<DefinitionOption | null>(() => (continuing.value ? null : definitions.picked.value));
const summaryOf = (option: DefinitionOption) => {
  const definition = option.definition;
  return [
    { key: 'harness', label: t('agents.newSession.definitionHarness'), value: definition?.harness ? harnessOf(definition.harness).label : '', mono: false },
    { key: 'model', label: t('agents.newSession.model'), value: definition?.model ?? t('agents.newSession.defaultModel'), mono: !!definition?.model },
    { key: 'effort', label: t('agents.newSession.effort'), value: definition?.effort ?? t('agents.newSession.defaultEffort'), mono: !!definition?.effort },
    ...(definition?.setup ? [{ key: 'setup', label: t('agents.newSession.definitionBundle'), value: definition.setup, mono: true }] : []),
  ];
};
const launchOptions = computed(() => takesLaunchOptions(kind.value) && !continuing.value && !chosenDefinition.value);
const listedProvider = computed(() => harness.value === 'terminal' ? null : profileFamily(harness.value) ?? harness.value);
const launchChoices = useLaunchChoices(listedProvider);
const accessWorktree = computed(() => {
  const plan = location.plan.value;
  if (plan.kind === 'use') return plan.worktree.id;
  const entities = berth?.entities.value;
  const project = location.project.value;
  return entities && project ? (worktreesOfProject(entities, project)[0]?.id ?? null) : null;
});
const paidBy = usePaidBy(accessWorktree);
const paidByShown = computed(() => paidBy.shown.value && !kinds.value.some((entry) => isNamedProfile(acpProviderOf(entry) ?? entry)) && kind.value !== 'terminal' && !continuing.value && !chosenDefinition.value);
const modelOptions = launchChoices.models;

watch(harness, (id) => {
  const useConfiguredDefaults = id === values.value['sessions.default_kind'];
  model.value = useConfiguredDefaults ? values.value['sessions.default_model'] : null;
  effort.value = useConfiguredDefaults ? values.value['sessions.default_effort'] : null;
}, { immediate: true });

watch(model, (next) => {
  const wanted = optional(effort.value);
  const chosen = modelOptions.value.find((option) => option.value === optional(next));
  if (wanted && chosen?.efforts.length && !chosen.efforts.includes(wanted)) effort.value = null;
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
      model: optional(model.value),
      effort: optional(effort.value),
      prompt: withPromptFrame({ before: before.value, after: after.value }, stripSpeechFillers(prompt.value)) ?? '',
      on: where.target(),
      isolation: where.placedIsolation.value,
    });
    prompt.value = '';
  });
}

async function submit(background = false) {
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
    const worktrees = await location.resolve(chosen.length > 1 ? chosen : ['']);
    let first: SessionRef | null = null;
    for (const [index, chosenKind] of chosen.entries()) {
      const sessionName = names[index];
      const worktree = worktrees[index];
      if (!sessionName || !worktree) continue;
      const acpProvider = acpProviderOf(chosenKind);
      const startingPrompt = withPromptFrame({ before: before.value, after: after.value }, stripSpeechFillers(prompt.value));
      const uploads = acpProvider ? (props.uploads ?? []) : [];
      const id =
        chosenKind === 'terminal'
          ? await createTerminal(worktree, sessionName)
          : acpProvider
            ? await createAcpAgent(worktree, sessionName, acpProvider, sessionName === defaults[index], {
              model: takesLaunchOptions(chosenKind) ? optional(model.value) : null,
              effort: takesLaunchOptions(chosenKind) ? optional(effort.value) : null,
              startingPrompt: uploads.length ? null : startingPrompt,
              access: paidByShown.value ? paidBy.requested.value : null,
            })
            : await createAgent({
              worktree,
              name: sessionName,
              kind: chosenKind as AgentKind,
              model: optional(model.value),
              effort: optional(effort.value),
              autoTitle: sessionName === defaults[index],
              startingPrompt,
              access: paidByShown.value ? paidBy.requested.value : null,
              backend: 'chat',
            });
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
  if (blockedExtras.value.length) return false;
  if (!continuing.value && !chosenDefinition.value && !KINDS.value.some((option) => option.value === kind.value && !option.disabled)) return false;
  return location.plan.value.kind !== 'incomplete' && !action.busy.value && (!continuing.value || !!chosenConversation.value) && !placeBlocked.value;
}

function onPromptKey(event: KeyboardEvent) {
  if (phone.value || event.key !== 'Enter' || event.shiftKey || event.isComposing || primaryPressed(event)) return;
  event.preventDefault();
  void submit();
}

function onBranchEnter() {
  void submit();
}

function onFormKey(event: KeyboardEvent) {
  if (event.key !== 'Enter' || event.isComposing || !onlyPrimaryPressed(event)) return;
  event.preventDefault();
  void submit(true);
}

const starting = shallowRef(!!props.autoStart);

onMounted(async () => {
  if (!props.autoStart) return;
  await submit();
  starting.value = false;
});

function onVisible(visible: boolean) {
  if (!visible) emit('close');
}
</script>

<template>
  <VDialog
    :visible="!starting"
    modal
    position="top"
    :closable="false"
    :aria-label="t('agents.newSession.title')"
    :style="{ width: '720px', maxWidth: '95vw' }"
    :pt="dialogPt"
    :draggable="false"
    @update:visible="onVisible"
  >
    <template #header>
      <span class="p-dialog-title">{{ t('agents.newSession.title') }}</span>
      <VButton v-if="phone" class="close" text severity="secondary" :aria-label="t('common.close')" data-testid="new-session-close" @click="emit('close')">
        <template #icon><X :size="18" /></template>
      </VButton>
      <VButton v-else class="esc" size="small" outlined severity="secondary" label="Esc" :aria-label="t('common.close')" data-testid="new-session-close" @click="emit('close')" />
    </template>
    <div v-if="noProjects" class="empty" data-testid="new-session-no-projects">
      <span class="empty-title">{{ t('agents.newSession.noProjectsTitle') }}</span>
      <span class="empty-text">{{ t('agents.newSession.noProjectsText') }}</span>
    </div>
    <form v-else class="form" data-testid="new-session-form" @submit.prevent="submit()" @keydown="onFormKey">
      <div class="body">
        <VMessage v-if="movedPresets" severity="info" size="small" data-testid="new-session-presets-moved">
          <span class="moved">
            <span>{{ t('agents.newSession.presetsMoved', { count: movedPresets }) }}</span>
            <VButton link size="small" :label="t('agents.newSession.dismiss')" data-testid="new-session-presets-moved-dismiss" @click="dismissMovedPresets" />
          </span>
        </VMessage>
        <ContinueConversation v-if="continuing" v-model="pickedConversation" :conversations="conversations" />
        <VTextarea
          v-else-if="kind !== 'terminal' || chosenDefinition"
          v-model="prompt"
          rows="2"
          auto-resize
          class="prompt"
          :autofocus="!phone"
          :aria-label="t('agents.newSession.prompt')"
          :placeholder="phone ? t('agents.newSession.promptPlaceholderPhone') : t('agents.newSession.promptPlaceholder')"
          data-testid="new-session-prompt"
          @keydown="onPromptKey"
        />
        <NewSessionTarget :state="location" :project-locked="projectLocked" :resume="continuing" @enter="onBranchEnter">
          <template #type>
            <ChipField v-if="!continuing && !chosenDefinition" :label="t('agents.newSession.agent')" data-testid="new-session-kind-field">
              <template #default="{ labelId, controlId }">
                <VSelect
                  :model-value="kind"
                  :options="KINDS"
                  option-label="label"
                  option-value="value"
                  option-disabled="disabled"
                  class="chip"
                  :label-id="controlId"
                  :aria-labelledby="labelId"
                  data-testid="new-session-kind"
                  @update:model-value="(value) => pickKind(value)"
                >
                  <template #option="{ option }">
                    <span class="kind-option" :data-state="option.state" :data-testid="`new-session-kind-${option.value}`">
                      <span class="kind-label">
                        <SquareTerminal v-if="option.value === 'terminal'" class="kind-icon" :size="14" aria-hidden="true" />
                        <HarnessIcon v-else :harness="profileFamily(option.provider?.id ?? '') ?? option.value" :size="14" aria-hidden="true" />
                        <span class="kind-name">{{ option.label }}</span>
                        <span v-if="option.value === 'terminal'" class="kind-sub">{{ t('agents.newSession.terminalHint') }}</span>
                      </span>
                      <span v-if="option.state === 'missing'" class="kind-badge">{{ t('agents.newSession.kindMissing') }}</span>
                      <template v-else-if="option.state === 'signedOut'">
                        <span class="kind-badge">{{ t('agents.newSession.kindSignedOut') }}</span>
                        <VButton v-if="option.provider" link size="small" :label="t('agents.newSession.kindSignIn')" data-testid="new-session-kind-sign-in" @mousedown.stop @click.stop="kindStates.signIn(option.provider)" />
                      </template>
                      <span v-else-if="option.state === 'checking' || option.state === 'unverified'" class="kind-badge">{{ t(option.state === 'checking' ? 'agents.newSession.kindChecking' : 'agents.newSession.kindUnverified') }}</span>
                      <SubscriptionLimitChip v-else-if="option.value !== 'terminal' && !placing" :provider="option.value" placement="option" />
                    </span>
                  </template>
                </VSelect>
              </template>
            </ChipField>
          </template>
        </NewSessionTarget>
        <VMessage v-if="!continuing && !chosenDefinition && previouslyPickedUnavailable" severity="warn" size="small" data-testid="new-session-selected-profile-unavailable">{{ t('agents.newSession.pickedProfileUnavailable') }}</VMessage>
        <SubscriptionLimitChip v-if="!continuing && !chosenDefinition && !placing && !previouslyPickedUnavailable" :provider="kind" :model="model ?? undefined" placement="selected" />
        <div class="chips" data-testid="new-session-options">
          <ChipField v-if="!continuing" class="field-input" :label="t('agents.newSession.definition')" data-testid="new-session-definition-field">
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
                class="chip definition-chip"
                :label-id="controlId"
                :aria-labelledby="labelId"
                data-testid="new-session-definition"
                @update:model-value="definitions.choose"
              >
                <template #value>
                  <span class="definition-value">
                    <span class="definition-label">{{ t('agents.newSession.definition') }}</span>
                    <span class="definition-name">{{ chosenDefinition?.title ?? t('agents.newSession.noDefinition') }}</span>
                  </span>
                </template>
                <template #optiongroup="{ option }">
                  <span v-if="option.label" class="definition-group">{{ option.label }}</span>
                </template>
                <template #option="{ option }">
                  <span class="definition-option" :data-disabled="option.disabled || undefined" :data-testid="`new-session-definition-${option.value || 'none'}`">
                    <span class="definition-text">
                      <span class="definition-title">{{ option.title }}</span>
                      <span v-if="option.meta" class="definition-meta" :class="{ mono: !!option.definition }">{{ option.meta }}</span>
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
          <template v-if="launchOptions">
            <ChipField class="field-input" :label="t('agents.newSession.model')" data-testid="new-session-model-field">
              <template #default="{ labelId, controlId }">
                <LaunchChoiceSelect
                  v-model="model"
                  :harness="listedProvider"
                  field="model"
                  class="chip chip-input"
                  :label-id="controlId"
                  :aria-labelledby="labelId"
                  data-testid="new-session-model"
                />
              </template>
            </ChipField>
            <ChipField class="field-input" :label="t('agents.newSession.effort')" data-testid="new-session-effort-field">
              <template #default="{ labelId, controlId }">
                <LaunchChoiceSelect
                  v-model="effort"
                  :harness="listedProvider"
                  field="effort"
                  :model="model"
                  class="chip chip-input"
                  :label-id="controlId"
                  :aria-labelledby="labelId"
                  data-testid="new-session-effort"
                />
              </template>
            </ChipField>
          </template>
          <ChipField v-if="paidByShown" class="field-input" :label="t('access.paidBy.label')" :fixed="paidBy.single.value" data-testid="new-session-paid-by-field">
            <template #default="{ labelId, controlId }">
              <span v-if="paidBy.single.value" :id="controlId" class="chip paid-by-text" data-testid="new-session-paid-by">
                <span class="definition-label">{{ t('access.paidBy.label') }}</span>
                <span class="definition-name">{{ paidBy.chosenTitle.value }}</span>
              </span>
              <VSelect
                v-else
                :model-value="paidBy.chosen.value"
                :options="paidBy.options.value"
                option-label="title"
                option-value="value"
                option-disabled="disabled"
                class="chip definition-chip"
                :label-id="controlId"
                :aria-labelledby="labelId"
                data-testid="new-session-paid-by"
                @update:model-value="paidBy.pick"
              >
                <template #value>
                  <span class="definition-value">
                    <span class="definition-label">{{ t('access.paidBy.label') }}</span>
                    <span class="definition-name">{{ paidBy.chosenTitle.value }}</span>
                  </span>
                </template>
                <template #option="{ option }">
                  <span class="definition-option" :data-disabled="option.disabled || undefined" :data-testid="`new-session-paid-by-${option.value}`">
                    <span class="definition-text">
                      <span class="definition-title">{{ option.title }}</span>
                      <span class="definition-meta">{{ option.meta }}</span>
                      <span v-if="option.reason" class="definition-reason">{{ option.reason }}</span>
                    </span>
                    <VTag v-if="option.isDefault" severity="secondary" class="definition-scope" :value="t('access.paidBy.workspaceDefault')" />
                  </span>
                </template>
              </VSelect>
            </template>
          </ChipField>
          <span class="spacer" />
          <VButton class="chips-action" size="small" severity="secondary" icon-pos="right" :label="continuing ? t('agents.newSession.newTask') : t('agents.newSession.continueMode')" :aria-pressed="continuing" data-testid="new-session-continue" @click="continuing = !continuing">
            <template #icon><component :is="continuing ? ChevronLeft : ChevronRight" :size="14" aria-hidden="true" /></template>
          </VButton>
          <VButton class="chips-action" size="small" severity="secondary" icon-pos="right" :label="expanded ? t('agents.newSession.fewer') : t('agents.newSession.more')" :aria-expanded="expanded" data-testid="new-session-more" @click="expanded = !expanded">
            <template #icon><component :is="expanded ? ChevronUp : ChevronDown" :size="14" aria-hidden="true" /></template>
          </VButton>
        </div>
        <div v-if="chosenDefinition" class="summary" data-testid="new-session-definition-summary">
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
        <div v-if="whereShown" class="where" data-testid="new-session-where">
          <ChipField class="field-input" :label="t('agents.newSession.where.label')" data-testid="new-session-where-field">
            <template #default="{ labelId, controlId }">
              <VSelect v-model="where.chosen.value" :options="where.options.value" option-label="label" option-value="value" class="chip" :label-id="controlId" :aria-labelledby="labelId" data-testid="new-session-where-machine" />
            </template>
          </ChipField>
          <VInputText v-if="placing && where.chosen.value === ANY_WITH_LABELS" v-model="where.labels.value" class="mono" :aria-label="t('agents.newSession.where.labels')" placeholder="os:linux, gpu" data-testid="new-session-where-labels" />
          <VSelectButton v-if="placing && !where.sandbox.value" v-model="where.isolation.value" :options="where.isolations.value" :label="t('agents.newSession.where.isolation')" data-testid="new-session-where-isolation" />
        </div>
        <VMessage v-if="placing && where.notice.value" :severity="where.notice.value.severity" size="small" data-testid="new-session-where-notice">{{ where.notice.value.text }}</VMessage>
        <label v-if="expanded && location.plan.value.kind === 'create'" class="row">
          <span class="row-label">{{ t('agents.newSession.setupCommand') }}</span>
          <VInputText v-model="location.setup.value" :placeholder="t('agents.newSession.setupPlaceholder')" class="row-input mono" data-testid="new-session-setup" />
        </label>
        <VMessage v-if="blockedExtras.length" severity="warn" size="small">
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
        <div v-if="expanded && kind !== 'terminal' && !continuing && !chosenDefinition" class="pair">
          <label class="field">
            <span>{{ t('agents.newSession.before') }}</span>
            <VInputText v-model="before" data-testid="new-session-before" />
          </label>
          <label class="field">
            <span>{{ t('agents.newSession.after') }}</span>
            <VInputText v-model="after" data-testid="new-session-after" />
          </label>
        </div>
      </div>
      <VMessage v-if="daemonDown" severity="error" size="small" data-testid="new-session-daemon-down">{{ t('agents.notices.offline') }}</VMessage>
      <VMessage v-else-if="action.error.value" severity="error" size="small" data-testid="new-session-error">{{ action.error.value }}</VMessage>
      <p v-if="placed" class="started" role="status" data-testid="new-session-placed">
        <span>{{ t('agents.newSession.where.placed', { machine: placed.machine }) }}</span>
        <VButton v-if="placed.channel" link size="small" :label="t('agents.newSession.where.openChannel')" data-testid="new-session-placed-open" @click="openChannel(placed.channel); emit('close')" />
      </p>
      <p v-if="started" class="started" role="status" data-testid="new-session-started">
        <span>{{ started.text }}</span>
        <VButton link size="small" :label="t('agents.newSession.startedOpen')" data-testid="new-session-started-open" @click="emit('created', started.session)" />
      </p>
      <div class="footer">
        <label v-if="!many && !continuing" class="name">
          <span>{{ t('agents.newSession.name') }}</span>
          <VInputText v-model="name" class="vr-outline-field" :placeholder="defaultName" data-testid="new-session-name" />
        </label>
        <span class="spacer" />
        <span v-if="!phone" class="hint" data-testid="new-session-background-hint">{{ t('agents.newSession.backgroundHint', { key: backgroundKey }) }}</span>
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
  </VDialog>
</template>

<style scoped>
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

.chip-input {
  width: 10.5rem;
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
  overflow: hidden;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.row-input {
  flex: 1;
  min-width: 0;
}

.mono {
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-label);
}

.hint {
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.empty {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
  padding: var(--vr-space-3) 0;
}

.empty-title {
  font-size: var(--vr-font-size-title);
  font-weight: 600;
}

.empty-text {
  color: var(--vr-color-text-muted);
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

.kind-option:has([data-grouped='true']) {
  flex-direction: column;
  align-items: stretch;
  gap: var(--vr-space-1);
}

.kind-option[data-state='signedOut'] {
  opacity: 0.75;
}

.kind-option[data-state='missing'] {
  opacity: 0.55;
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

.kind-name,
.kind-sub {
  min-width: 0;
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

.prompt {
  min-height: 64px;
  padding: 8px 10px;
  border: 1px solid var(--vr-color-border-control);
  border-radius: var(--vr-radius-md);
  background: var(--vr-color-surface-sunken);
  box-shadow: none;
  font-size: var(--vr-font-size-label);
  line-height: 1.5;
  resize: none;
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

.definition-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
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

.definition-title,
.definition-meta {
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
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: var(--vr-space-1);
  min-width: 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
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

:root[data-vr-viewport='phone'] .form {
  flex: 1 1 auto;
  min-height: 0;
}

:root[data-vr-viewport='phone'] .body {
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
  margin-right: -12px;
  scrollbar-gutter: stable;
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

:root[data-vr-viewport='phone'] .chip-input {
  width: 100%;
}

:root[data-vr-viewport='phone'] .chip {
  height: auto;
  min-height: var(--vr-size-row-touch);
}

:root[data-vr-viewport='phone'] .chips .spacer {
  display: none;
}

:root[data-vr-viewport='phone'] .chips-action {
  grid-column: 1 / -1;
  justify-content: space-between;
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

:root[data-vr-viewport='phone'] .footer .spacer {
  display: none;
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

</style>
