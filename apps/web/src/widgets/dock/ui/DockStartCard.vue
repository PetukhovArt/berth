<script setup lang="ts">
import { computed, shallowRef } from 'vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { shortcutLabel } from '../../../shared/lib/commands/keymap';
import { useSettings } from '../../../shared/config/settings/store';
import { profileFamily, useLaunchProviders } from '../../../shared/api/providers';
import { ArrowUp, ChevronDown, FolderPlus } from '../../../shared/ui/icons';
import { VButton, VEmptyState, VTextarea, vTooltip } from '../../../shared/ui/kit';
import { AttachmentChip, describeLaunchUnavailability, preferredProfileId, resolveLaunchChoice, resolveLaunchDefaults, uploadSrc, useAttachments, useBerth, useLaunchChoices, useOpenWorkspace } from '../../../entities/session';
import { creatingIn, defaultMainTarget, startCreate, useKindStates } from '../../../features/new-session';
import { ProjectActions } from '../../../features/manage-workspace';

const berth = useBerth();
const noProjects = computed(() => berth?.connection.value.state === 'connected' && !berth.entities.value.projects.size);
const openWorkspace = useOpenWorkspace();
const addWorkspaceId = computed(() => openWorkspace.value ?? berth?.tree.value[0]?.id);
const target = computed(() => defaultMainTarget());
const projectPath = computed(() => target.value?.worktree.path ?? null);
const { loading, providers, selectableProviders, autoStartProvider } = useLaunchProviders(projectPath);
const kindStates = useKindStates();
const { loaded, ioError, launchSettingsReady, values } = useSettings();
const prompt = shallowRef('');
const notice = shallowRef('');
const attachments = useAttachments(
  () => true,
  (text) => (notice.value = text),
);
const preferred = computed(() => preferredProfileId(values.value));
const resolved = computed(() => resolveLaunchChoice(preferred.value, providers.value, selectableProviders.value));
const provider = computed(() => launchSettingsReady.value ? autoStartProvider(preferred.value) : undefined);
const takesFiles = computed(() => !!provider.value);
const providerId = computed(() => provider.value?.id ?? null);
const { knownEffortsFor, defaultModel, defaultEffortFor } = useLaunchChoices(providerId, () => providerId.value ? profileFamily(providerId.value) : null);
const defaults = computed(() => resolveLaunchDefaults({ mode: 'session', kind: providerId.value, settings: values.value }, { effortsForModel: knownEffortsFor }));
const cliState = computed(() => {
  if ((!loaded.value && !ioError.value) || loading.value) return 'checking';
  if (!launchSettingsReady.value) return 'settingsUnavailable';
  return provider.value ? kindStates.stateOf(provider.value) : 'missing';
});
const starting = computed(() => !!creatingIn.value?.autoStartProvider);
const attachmentsBlocked = computed(() => attachments.preparing.value || attachments.failed.value);
const canStart = computed(() => !!target.value && cliState.value === 'ready' && !starting.value && !attachmentsBlocked.value);
const cliMessage = computed(() => {
  switch (cliState.value) {
    case 'ready': return '';
    case 'checking': return t('agents.newSession.kindChecking');
    case 'signedOut': return t('agents.newSession.kindSignedOut');
    case 'unverified': return t('agents.newSession.kindUnverified');
    case 'settingsUnavailable': return t('agents.newSession.launchSettingsUnavailable');
    case 'missing': return resolved.value.mode === 'unavailable' ? describeLaunchUnavailability(resolved.value) : t('workbench.startCard.cliUnavailable');
  }
});

const agent = computed(() => {
  if (!provider.value) return resolved.value.mode === 'unavailable' ? resolved.value.name : resolved.value.provider.name;
  const { model, effort } = defaults.value;
  const effectiveEffort = effort ?? defaultEffortFor(model);
  const effortLabel = effectiveEffort?.toLowerCase() === 'xhigh' ? 'xHigh' : effectiveEffort;
  return [provider.value.name, model ?? defaultModel.value ?? t('agents.newSession.defaultModel'), effortLabel ?? t('agents.newSession.defaultEffort')].join(' · ');
});

const worktreeLabel = computed(() => {
  const worktree = target.value?.worktree;
  return worktree ? t(worktree.is_main ? 'agents.worktree.main' : 'workbench.startCard.worktree', { branch: worktree.branch }) : '';
});
const chips = computed(() => [target.value?.project.name ?? '', worktreeLabel.value, agent.value].filter(Boolean));
const keys = computed(() => [
  shortcutLabel('sidebar.search') ? t('workbench.pickKeys.search', { key: shortcutLabel('sidebar.search') }) : '',
  shortcutLabel('agents.newSession') ? t('workbench.pickKeys.newSession', { key: shortcutLabel('agents.newSession') }) : '',
].filter(Boolean));

function launch(autoStartProvider?: string) {
  return { prompt: prompt.value.trim() || undefined, uploads: attachments.uploads.value, autoStartProvider };
}

function start() {
  if (canStart.value && target.value && provider.value) startCreate(target.value.worktree.id, false, launch(provider.value.id));
}

function openOptions() {
  if (!starting.value && !attachmentsBlocked.value) startCreate(target.value?.worktree.id ?? null, false, launch());
}

function onDrop(event: DragEvent) {
  const files = event.dataTransfer?.files;
  if (!files?.length) return;
  notice.value = '';
  if (takesFiles.value) void attachments.add(Array.from(files));
  else notice.value = t('workbench.startCard.noFiles');
}

function onKey(event: KeyboardEvent) {
  if (event.key !== 'Enter' || event.shiftKey || event.isComposing) return;
  event.preventDefault();
  start();
}
</script>

<template>
  <div class="start" data-testid="dock-start">
    <VEmptyState v-if="noProjects" :icon="FolderPlus" :title="t('agents.newSession.noProjectsTitle')" :description="t('agents.newSession.noProjectsText')" data-testid="dock-start-no-projects">
      <template v-if="addWorkspaceId" #action>
        <ProjectActions :workspace-id="addWorkspaceId" primary />
      </template>
    </VEmptyState>
    <div v-else-if="target" class="card-wrap" data-testid="dock-start-card">
      <h2 class="title">{{ t('workbench.startCard.title') }}</h2>
      <div class="card" data-testid="dock-start-box" @dragover.prevent @drop.prevent="onDrop">
        <div v-if="attachments.entries.value.length" class="files" data-testid="dock-start-attachments">
          <AttachmentChip v-for="entry in attachments.entries.value" :key="entry.id"
            :label="attachments.label(entry)"
            :src="entry.state === 'ready' ? uploadSrc(entry.upload) : undefined"
            :optimized="entry.state === 'ready' && entry.optimized"
            :issue="entry.state === 'ready' ? undefined : entry.state === 'preparing' ? { state: 'preparing' } : { state: 'failed', message: attachments.error(entry), retryable: entry.reason === 'overBudget' || entry.reason === 'unreadableImage' }"
            removable @remove="attachments.remove(entry.id)" @retry="attachments.retry(entry.id)" />
          <span v-if="attachments.preparing.value || attachments.failed.value || attachments.entries.value.length > 1" role="status">
            {{ t('chat.attach.readyCount', { ready: attachments.pending.value.length, total: attachments.entries.value.length }) }}
            <template v-if="attachments.preparing.value"> · {{ t('chat.attach.preparing') }}</template>
          </span>
          <span v-if="attachments.failed.value" role="status">{{ t('chat.attach.resolveFailed') }}</span>
        </div>
        <VTextarea v-model="prompt" rows="3" auto-resize class="prompt" :aria-label="t('workbench.startCard.placeholder')" :placeholder="t('workbench.startCard.placeholder')" data-testid="dock-start-prompt" @keydown="onKey" />
        <div class="bar">
          <div class="choices">
            <VButton v-for="chip in chips" :key="chip" v-tooltip="chip + ' · ' + t('workbench.startCard.options')" class="vr-chip-button" :label="chip" icon-pos="right" severity="secondary" size="small" :disabled="starting || attachmentsBlocked" data-testid="dock-start-chip" @click="openOptions">
              <template #icon><ChevronDown :size="12" :stroke-width="1.8" /></template>
            </VButton>
          </div>
          <div class="launch">
            <span v-if="canStart" class="enter">{{ t('workbench.startCard.enter') }}</span>
            <VButton v-tooltip="t('workbench.startCard.start')" class="vr-touch-target" size="small" :aria-label="t('workbench.startCard.start')" :loading="starting" :disabled="!canStart" data-testid="dock-start-go" @click="start">
              <template #icon><ArrowUp :size="14" :stroke-width="1.9" /></template>
            </VButton>
          </div>
        </div>
      </div>
      <p v-if="notice || cliMessage" class="foot" role="status" data-testid="dock-start-notice">{{ notice || cliMessage }}</p>
    </div>
    <template v-else>
      <p class="hint">{{ t('workbench.pick') }}</p>
      <p v-if="keys.length" class="keys">{{ keys.join(' · ') }}</p>
    </template>
  </div>
</template>

<style scoped>
.start {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--vr-space-3);
  height: 100%;
  padding: var(--vr-space-6);
}

.card-wrap {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
  width: 100%;
  max-width: 640px;
}

.title {
  margin: 0;
  font-size: var(--vr-font-size-xl);
  font-weight: 600;
  color: var(--vr-color-text);
}

.card {
  display: flex;
  flex-direction: column;
  background: var(--vr-color-surface);
  border: 1px solid var(--vr-color-border-strong);
  border-radius: var(--vr-radius-2xl);
}

.card:focus-within {
  border-color: var(--vr-color-focus);
  outline: 2px solid var(--vr-color-focus);
  outline-offset: -1px;
}

.files {
  display: flex;
  flex-wrap: wrap;
  gap: var(--vr-space-2);
  padding: var(--vr-space-3) var(--vr-space-4) 0;
}

.prompt {
  width: 100%;
  max-height: min(35dvh, 14rem);
  overflow-y: auto;
  padding: var(--vr-space-3) var(--vr-space-4) var(--vr-space-2);
  font-size: var(--vr-font-size-sm);
  resize: none;
  background: transparent;
  border: 0;
  box-shadow: none;
  outline: none;
}

.bar {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  align-items: end;
  gap: var(--vr-space-2);
  padding: var(--vr-space-2) var(--vr-space-3) var(--vr-space-3);
  font-size: var(--vr-font-size-xs);
}

.choices,
.launch {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
}

.choices {
  flex-wrap: wrap;
  min-width: 0;
}

.choices > * {
  flex: 0 1 auto;
  min-width: 0;
  max-width: 100%;
}

.launch {
  flex: none;
}

.enter {
  color: var(--vr-color-text-subtle);
  white-space: nowrap;
}

@media (hover: none) and (pointer: coarse) {
  .enter {
    display: none;
  }
}

:root[data-vr-viewport='phone'] .start {
  justify-content: flex-start;
  overflow-y: auto;
  overscroll-behavior: contain;
  padding: clamp(var(--vr-space-4), 10dvh, 5rem) var(--vr-page-gutter) var(--vr-space-4);
}

:root[data-vr-viewport='phone'] .title {
  font-size: var(--vr-font-size-lg);
}

:root[data-vr-viewport='phone'] .enter {
  display: none;
}

.foot {
  margin: 0;
  overflow-wrap: anywhere;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.hint {
  margin: 0;
  font-size: var(--vr-font-size-title);
  color: var(--vr-color-text-muted);
}

.keys {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-subtle);
}
</style>
