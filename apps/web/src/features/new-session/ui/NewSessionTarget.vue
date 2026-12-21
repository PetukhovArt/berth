<script setup lang="ts">
import { computed } from 'vue';
import { VMessage, VSelect, VSelectButton, VTag, VTextarea } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { useBerth } from '../../../entities/session';
import type { BranchMode, SessionTarget } from '../model/sessionTarget';
import type { EntryMode } from '../model/workspaceWorktree';
import ChipField from './ChipField.vue';

const props = defineProps<{ state: SessionTarget; projectLocked: boolean; resume: boolean; advanced: boolean }>();
const emit = defineEmits<{ enter: [] }>();

function onBranchEnter(event: KeyboardEvent) {
  if (event.isComposing) return;
  event.preventDefault();
  if (!event.shiftKey && !event.altKey && !event.ctrlKey && !event.metaKey) emit('enter');
}

function onBranchPaste(event: ClipboardEvent) {
  const field = event.target;
  const text = event.clipboardData?.getData('text');
  if (!(field instanceof HTMLTextAreaElement) || !text || !/[\r\n]/.test(text)) return;
  event.preventDefault();
  field.setRangeText(text.replace(/^[\r\n]+|[\r\n]+$/g, '').replace(/[\r\n]+/g, '-'), field.selectionStart, field.selectionEnd, 'end');
  field.dispatchEvent(new Event('input', { bubbles: true }));
}
const berth = useBerth();
const { project, target, mode, existing, fresh, setup, base, baseOptions, baseChoice, branches, branchesError, loading, count, sharesBranch, projects, targets, creating, plan, entries } = props.state;

const ENTRY_MODES = computed<{ value: EntryMode; label: string; title?: string; testId: string }[]>(() => [
  { value: 'off', label: t('agents.newSession.entryOff'), testId: 'new-session-entry-off' },
  { value: 'read', label: t('agents.newSession.entryRead'), title: t('agents.newSession.entryReadHint'), testId: 'new-session-entry-read' },
  { value: 'write', label: t('agents.newSession.entryWrite'), title: t('agents.newSession.entryWriteHint'), testId: 'new-session-entry-write' },
]);

const showEntries = computed(() => creating.value && entries.candidates.value.length > 0 && (props.advanced || entries.active.value));

function setEntry(project: string, value: unknown) {
  if (value === 'off' || value === 'read' || value === 'write') entries.set(project, value);
}

const entriesPlan = computed(() => {
  const write = [projectLabel.value, ...entries.write.value.map((entry) => entry.label)].join(', ');
  const read = entries.read.value.map((entry) => entry.label).join(', ');
  return read ? t('agents.newSession.planWorkspaceWorktreeRead', { write, read }) : t('agents.newSession.planWorkspaceWorktree', { write });
});

const baseModel = computed({
  get: () => base.value,
  set: (value: string | null) => {
    baseChoice.value = value;
  },
});

const MODES = computed<{ label: string; value: BranchMode; disabled?: boolean }[]>(() => [
  { label: t('agents.newSession.branchCurrent'), value: 'current' },
  { label: t('agents.newSession.branchExisting'), value: 'existing', disabled: !branches.value },
  { label: t('agents.newSession.branchNew'), value: 'new' },
]);

const branchOptions = computed(() =>
  (branches.value ?? []).map((branch) => {
    const holder = branch.worktree ? berth?.entities.value.worktrees.get(branch.worktree) : undefined;
    const where = holder ? (holder.is_main ? t('agents.newSession.inMain') : t('agents.newSession.inWorktree')) : t('agents.newSession.noCheckout');
    return { label: `${branch.name} · ${where}`, value: branch.name };
  }),
);

const projectLabel = computed(() => projects.value.find((each) => each.id === project.value)?.label ?? '');

const setupNote = computed(() => (plan.value.kind === 'create' && setup.value.trim() ? t('agents.newSession.planSetup', { command: setup.value.trim() }) : ''));

const summary = computed(() => {
  const current = plan.value;
  if (current.kind === 'incomplete') return current.reason;
  if (creating.value && entries.active.value) return entriesPlan.value;
  if (current.kind === 'use') {
    const { is_main: main, branch } = current.worktree;
    if (props.resume) return t(main ? 'agents.newSession.planMainResume' : 'agents.newSession.planUseResume', { branch });
    return t(main ? 'agents.newSession.planMain' : 'agents.newSession.planUse', { branch });
  }
  if (!current.branch) return current.base ? t('agents.newSession.planCreateGeneratedFrom', { base: current.base }) : t('agents.newSession.planCreateGenerated');
  if (count.value > 1 && !sharesBranch.value) return t('agents.newSession.planCreateEach');
  if (current.fetch && current.base) return t('agents.newSession.planCreateFresh', { base: current.base });
  return current.base ? t('agents.newSession.planCreateFrom', { base: current.base }) : t('agents.newSession.planCreate');
});
</script>

<template>
  <div class="target" data-testid="new-session-target">
    <div class="chips">
      <ChipField v-if="!projectLocked" :label="t('agents.newSession.project')" data-testid="new-session-project-field">
        <template #default="{ labelId, controlId }">
          <VSelect v-model="project" :options="projects" option-label="label" option-value="id" class="chip new-session-hit-select" :label-id="controlId" :aria-labelledby="labelId" data-testid="new-session-project" />
        </template>
      </ChipField>
      <ChipField v-else fixed :label="t('agents.newSession.project')" data-testid="new-session-project-field">
        <template #default="{ labelId }">
          <span class="chip fixed" role="group" :aria-labelledby="labelId" data-testid="new-session-project-name">{{ projectLabel }}</span>
        </template>
      </ChipField>
      <ChipField :label="t('agents.newSession.target')" data-testid="new-session-worktree-field">
        <template #default="{ labelId, controlId }">
          <VSelect v-model="target" :options="targets" option-label="label" option-value="id" class="chip new-session-hit-select" :label-id="controlId" :aria-labelledby="labelId" data-testid="new-session-worktree" />
        </template>
      </ChipField>
      <ChipField v-if="creating && baseOptions.length && !entries.active.value":label="t('agents.newSession.base')" data-testid="new-session-base-field">
        <template #default="{ labelId, controlId }">
          <VSelect
            v-model="baseModel"
            :options="baseOptions"
            option-label="label"
            option-value="id"
            filter
            class="chip new-session-hit-select"
            :label-id="controlId"
            :aria-labelledby="labelId"
            data-testid="new-session-base"
          >
            <template #value="{ value }">{{ t('agents.newSession.branchFrom', { base: value }) }}</template>
          </VSelect>
        </template>
      </ChipField>
      <ChipField v-if="!creating" :label="t('agents.newSession.branch')" data-testid="new-session-branch-field">
        <template #default="{ labelId, controlId }">
          <VSelect v-model="mode" :options="MODES" option-label="label" option-value="value" option-disabled="disabled" class="chip new-session-hit-select" :label-id="controlId" :aria-labelledby="labelId" data-testid="new-session-branch-mode" />
        </template>
      </ChipField>
      <slot name="type" />
    </div>
    <label v-if="!creating && mode === 'existing'" class="row">
      <span class="row-label">{{ t('agents.newSession.existingBranch') }}</span>
      <VSelect
        v-model="existing"
        :options="branchOptions"
        option-label="label"
        option-value="value"
        filter
        :loading="loading"
        :placeholder="t('agents.newSession.pickBranch')"
        :aria-label="t('agents.newSession.existingBranch')"
        class="row-input new-session-hit-select"
        data-testid="new-session-existing-branch"
      />
    </label>
    <label v-if="creating || mode === 'new'" class="row">
      <span class="row-label">{{ t('agents.newSession.newBranch') }}</span>
      <VTextarea v-model="fresh" rows="1" auto-resize :placeholder="t('agents.newSession.typeBranch')" class="row-input mono branch" data-testid="new-session-new-branch" @keydown.enter="onBranchEnter" @paste="onBranchPaste" />
    </label>
    <div v-if="showEntries" class="entries" role="group" :aria-label="t('agents.newSession.entries')" data-testid="new-session-entries">
      <div class="entries-head">
        <span class="row-label">{{ t('agents.newSession.entries') }}</span>
        <span class="entries-hint">{{ t('agents.newSession.entriesHint') }}</span>
      </div>
      <div class="entry" data-testid="new-session-entry-primary">
        <span class="entry-name">{{ projectLabel }}</span>
        <VTag severity="secondary" :value="t('agents.newSession.entryPrimary')" />
      </div>
      <div v-for="candidate in entries.candidates.value" :key="candidate.id" class="entry" :data-testid="`new-session-entry-${candidate.label}`">
        <span class="entry-name">{{ candidate.label }}</span>
        <VSelectButton
          :model-value="entries.modes.value[candidate.id] ?? 'off'"
          :options="ENTRY_MODES"
          :label="t('agents.newSession.entryMode', { project: candidate.label })"
          @update:model-value="(value) => setEntry(candidate.id, value)"
        />
      </div>
    </div>
    <VMessage v-if="branchesError"severity="warn" size="small" data-testid="new-session-branches-error">{{ t('agents.newSession.branchesFailed', { error: branchesError }) }}</VMessage>
    <div v-if="plan.kind !== 'use' || mode !== 'current' || resume" class="summary" :data-plan="plan.kind" data-testid="new-session-plan">
      <svg class="arrow" width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 8h10M9 4l4 4-4 4" /></svg>
      <div>
        <span>{{ summary }}</span>
        <div v-if="setupNote" data-testid="new-session-setup-plan" class="setup">{{ setupNote }}</div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.target {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
}

.chips {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.chip {
  min-width: 0;
}

.fixed {
  display: inline-flex;
  align-items: center;
  padding: 0 9px;
  font-size: var(--vr-font-size-sm);
  line-height: 1;
  color: var(--vr-color-text);
  white-space: nowrap;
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
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.row-input {
  flex: 1;
  min-width: 0;
  border-radius: var(--vr-radius-sm);
}

.mono {
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-label);
}

.branch {
  resize: none;
  overflow-wrap: anywhere;
}

.summary {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  font-size: var(--vr-font-size-label);
  line-height: 1.4;
  color: var(--vr-color-text-muted);
}

.setup {
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-xs);
}

.entries {
  display: flex;
  flex-direction: column;
}

.entries-head {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  gap: var(--vr-space-2);
  padding-bottom: var(--vr-space-1);
}

.entries-hint {
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-subtle);
}

.entry {
  display: flex;
  align-items: center;
  gap: 10px;
  min-height: 2rem;
  padding: 2px 0;
  border-top: 1px solid var(--vr-color-border);
}

.entry-name {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: var(--vr-font-size-sm);
  color: var(--vr-color-text);
}

.arrow {
  flex: none;
  margin-top: 2px;
  color: currentColor;
}

:root[data-vr-viewport='phone'] .chips {
  flex-direction: column;
}

:root[data-vr-viewport='phone'] .chip {
  height: auto;
  min-height: var(--vr-size-row-touch);
}

:root[data-vr-viewport='phone'] .fixed {
  min-height: var(--vr-size-row-touch);
  white-space: normal;
  overflow-wrap: anywhere;
}

:root[data-vr-viewport='phone'] .row {
  flex-direction: column;
  align-items: stretch;
  gap: var(--vr-space-1);
}

:root[data-vr-viewport='phone'] .entry {
  flex-direction: column;
  align-items: stretch;
  gap: var(--vr-space-1);
  min-height: var(--vr-size-row-touch);
  padding: var(--vr-space-2) 0;
}

:root[data-vr-viewport='phone'] .entry-name {
  white-space: normal;
  overflow-wrap: anywhere;
}

:root[data-vr-viewport='phone'] .row-label {
  width: auto;
}

:root[data-vr-viewport='phone'] .row-input {
  flex: none;
}
</style>
