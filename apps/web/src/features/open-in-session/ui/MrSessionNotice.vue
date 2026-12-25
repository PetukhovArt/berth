<script setup lang="ts">
import { computed, shallowRef } from 'vue';
import { LoaderCircle, TriangleAlert, X } from '../../../shared/ui/icons';
import { VButton, VMessage, VSelect, vTooltip, VIconButton } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import type { RepoRef } from '../../../entities/repo';
import { useOpenInSession, type MrRun } from '../model/openInSession';

const props = defineProps<{ run: MrRun }>();
defineSlots<{ project(props: { repo: RepoRef }): unknown }>();

const { open, dismiss } = useOpenInSession();
const selected = shallowRef<string | null>(null);
const chosen = computed(() => props.run.profileChoices?.find(({ value }) => value === selected.value));
function pick(value: unknown) {
  selected.value = props.run.profileChoices?.find((option) => option.value === value)?.value ?? null;
}
function startWithProfile() {
  const id = chosen.value?.value;
  if (!id) return;
  selected.value = null;
  void open(props.run.item, props.run.refs, 'new', id);
}
</script>

<template>
  <div class="notice" :data-state="run.busy ? 'busy' : run.error ? 'error' : run.needsProject ? 'project' : run.endedChoice ? 'choice' : 'warning'" role="status" data-testid="mr-session-notice">
    <div class="head">
      <LoaderCircle v-if="run.busy" :size="12" class="vr-spin" />
      <TriangleAlert v-else :size="12" />
      <span v-tooltip="run.label" class="label vr-truncate">{{ run.label }}</span>
      <VIconButton v-if="!run.busy" class="close" :label="t('forge.openSession.dismiss')" data-testid="mr-session-dismiss" @click="dismiss(run.id)">
        <template #icon><X :size="12" /></template>
      </VIconButton>
    </div>
    <p v-if="run.message" class="text" data-testid="mr-session-message">{{ run.message }}</p>
    <VMessage v-if="run.error" severity="error" data-testid="mr-session-error">{{ run.error }}</VMessage>
    <p v-if="run.warning" class="text warning" data-testid="mr-session-warning">{{ run.warning }}</p>
    <div v-if="!run.busy && run.endedChoice" class="actions">
      <VButton :label="t('forge.openSession.continueEnded')" size="small" severity="secondary" data-testid="mr-session-continue" @click="open(run.item, run.refs, 'continue')" />
      <VButton :label="t('forge.openSession.newSession')" size="small" text severity="secondary" data-testid="mr-session-new" @click="open(run.item, run.refs, 'new')" />
    </div>
    <div v-else-if="!run.busy && (run.error || run.needsProject)" class="actions">
      <VSelect v-if="run.profileChoices?.length" :model-value="chosen?.value ?? null" :options="run.profileChoices" option-label="label" option-value="value" :placeholder="t('forge.openSession.chooseProfile')" :aria-label="t('forge.openSession.chooseProfile')" class="profile-choice" data-testid="mr-session-profile" @update:model-value="pick" />
      <VButton v-if="run.profileChoices?.length" :label="t('forge.openSession.startWithProfile')" :disabled="!chosen" size="small" severity="secondary" data-testid="mr-session-start-profile" @click="startWithProfile" />
      <slot v-if="run.needsProject" name="project" :repo="run.needsProject" />
      <VButton :label="t('forge.openSession.retry')" size="small" text severity="secondary" data-testid="mr-session-retry" @click="open(run.item, run.refs, run.choice, run.profileId)" />
    </div>
  </div>
</template>

<style scoped>
.notice {
  margin: 0 0 var(--vr-space-2);
  padding: var(--vr-space-2);
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text);
  background: var(--vr-color-surface-muted);
  border-radius: var(--vr-radius-md);
}

.head {
  display: flex;
  align-items: center;
  gap: var(--vr-space-1);
  min-width: 0;
}

.label {
  flex: 1;
  font-weight: 500;
}

.close {
  flex: none;
  width: 24px;
  height: 24px;
}

.text {
  margin: var(--vr-space-1) 0 0;
  overflow-wrap: anywhere;
  color: var(--vr-color-text-muted);
}

.warning {
  color: var(--vr-color-conflict);
}

.profile-choice {
  width: 100%;
  min-width: 0;
}

.actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-1);
  margin-top: var(--vr-space-1);
}
@media (pointer: coarse) {
  .notice .close { width: var(--vr-size-touch); min-width: var(--vr-size-touch); min-height: var(--vr-size-touch); }
  .notice .actions > button { min-width: var(--vr-size-touch); min-height: var(--vr-size-touch); }
}
</style>
