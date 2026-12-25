<script setup lang="ts">
import { computed, shallowRef } from 'vue';
import { Check, ChevronRight, FolderPlus, Layers, SlidersHorizontal, TriangleAlert, Users } from '../../../shared/ui/icons';
import { VButton, VMessage, VRowButton, useIsPhone, vTooltip } from '../../../shared/ui/kit';
import { compareText, t } from '../../../shared/lib/i18n/i18n';
import { describeError, openTeamWorkspace, openWorkspace, refreshTeamOrg, useBerth, useOpenTeamWorkspace, useOpenWorkspace, useTeamOrg } from '../../../entities/session';
import WorkspaceActions from './WorkspaceActions.vue';

const props = defineProps<{ console?: boolean }>();
const emit = defineEmits<{ chosen: []; console: []; addProject: [] }>();

const ALL = 'all';

const berth = useBerth();
const phone = useIsPhone();
const open = useOpenWorkspace();
const openTeam = useOpenTeamWorkspace();
const team = useTeamOrg();
const error = shallowRef<string | null>(null);
const retrying = shallowRef(false);

const workspaces = computed(() => [...(berth?.entities.value.workspaces.values() ?? [])].sort((a, b) => compareText(a.name, b.name)));
const rows = computed(() => [...(workspaces.value.length > 1 ? [{ id: ALL, name: t('titleBar.workspace.all'), editable: false }] : []), ...workspaces.value.map((workspace) => ({ id: workspace.id, name: workspace.name, editable: true }))]);
const current = computed(() => {
  if (openTeam.value) return null;
  return open.value ?? (workspaces.value.length === 1 ? (workspaces.value[0]?.id ?? ALL) : ALL);
});

async function choose(id: string) {
  error.value = null;
  try {
    await openWorkspace(id === ALL ? null : id);
    emit('chosen');
  } catch (failure) {
    error.value = describeError(failure);
  }
}

function chooseTeam(id: string) {
  error.value = null;
  openTeamWorkspace(id);
  emit('chosen');
}

async function retry() {
  retrying.value = true;
  try {
    await refreshTeamOrg();
  } finally {
    retrying.value = false;
  }
}
</script>

<template>
  <nav class="menu" :aria-label="t('titleBar.workspace.menu')" data-testid="workspace-switcher-menu">
    <div class="utility-rows">
      <VRowButton v-if="props.console" data-testid="workspace-console-open" aria-haspopup="dialog" @click="emit('console')">
        <template #leading><SlidersHorizontal :size="14" /></template>{{ t('titleBar.workspace.console') }}
        <template #trailing><ChevronRight :size="14" /></template>
      </VRowButton>
      <VRowButton v-if="workspaces.length" data-testid="workspace-add-project" aria-haspopup="dialog" @click="emit('addProject')">
        <template #leading><FolderPlus :size="14" /></template>{{ t('agents.project.add') }}
        <template #trailing><ChevronRight :size="14" /></template>
      </VRowButton>
    </div>
    <h3 v-if="team" class="heading" data-testid="workspace-group-personal">{{ t('titleBar.workspace.personal') }}</h3>
    <div v-for="row in rows" :key="row.id" class="row" :data-active="current === row.id || undefined">
      <VRowButton class="pick" :active="current === row.id" :data-testid="`workspace-switch-${row.id}`" @click="choose(row.id)">
        <template #leading><Layers :size="14" /></template>
        <span class="name vr-truncate">{{ row.name }}</span>
        <template v-if="current === row.id" #trailing><Check :size="14" /></template>
      </VRowButton>
      <div v-if="row.editable" class="row-actions">
        <WorkspaceActions :workspace-id="row.id" :inline="!phone" />
      </div>
    </div>
    <template v-if="team">
      <h3 class="heading team" data-testid="workspace-group-team"><Users :size="14" />{{ t('titleBar.workspace.team', { host: team.host }) }}</h3>
      <div v-if="team.error !== null" v-tooltip="team.error || undefined" class="down" role="status" data-testid="workspace-team-unreachable">
        <TriangleAlert class="alert" :size="14" />
        <span class="down-text">{{ t('titleBar.workspace.unreachable', { host: team.host }) }}</span>
        <VButton link size="small" :label="t('titleBar.workspace.tryAgain')" :loading="retrying" data-testid="workspace-team-retry" @click="retry" />
      </div>
      <template v-else>
        <div v-for="workspace in team.workspaces" :key="workspace.id" class="row team-row" :data-active="openTeam?.id === workspace.id || undefined">
          <VRowButton class="pick" :active="openTeam?.id === workspace.id" :data-testid="`workspace-switch-team-${workspace.id}`" @click="chooseTeam(workspace.id)">
            <template #leading><Users :size="14" /></template>
            <span class="name vr-truncate">{{ workspace.name }}</span>
            <span class="managed vr-wide-only">{{ t('titleBar.workspace.managed') }}</span>
            <template v-if="openTeam?.id === workspace.id" #trailing><Check :size="14" /></template>
          </VRowButton>
        </div>
      </template>
    </template>
    <VMessage v-if="error" severity="error" data-testid="workspace-switch-error">{{ error }}</VMessage>
    <div class="create"><WorkspaceActions /></div>
  </nav>
</template>

<style scoped>
.menu {
  display: flex;
  flex-direction: column;
  min-width: 220px;
  max-width: 300px;
}

.utility-rows { margin-block-end: var(--vr-space-1); padding-block-end: var(--vr-space-1); border-block-end: 1px solid var(--vr-color-border); }

.heading {
  display: flex;
  align-items: center;
  gap: var(--vr-space-1);
  margin: 0;
  padding: var(--vr-space-2) var(--vr-space-2) var(--vr-space-1);
  font-size: var(--vr-font-size-xs);
  font-weight: 400;
  color: var(--vr-color-text-subtle);
}

.heading.team {
  margin-top: var(--vr-space-1);
  border-top: 1px solid var(--vr-color-border);
}

.row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  border-radius: var(--vr-radius-md);
}

.row[data-active='true']:not(:has(.inline)) {
  background: var(--vr-color-nav-active);
}

@media (hover: hover) {
  .row:hover:not(:has(.inline)) {
    background: var(--vr-color-nav-hover);
  }
}

.row:has(.pick:focus-visible) {
  outline: 2px solid var(--vr-color-focus);
  outline-offset: -2px;
}

.row :deep(.pick.row-button:hover:not(:disabled)),
.row :deep(.pick.row-button[data-active]) {
  background: transparent;
}

.row :deep(.pick.row-button:focus-visible) {
  outline: none;
}

.row .row-actions :deep(button:hover:not(:disabled)) {
  background: color-mix(in srgb, var(--vr-color-text) 10%, transparent);
}

.pick {
  flex: 1 1 0;
  min-width: 0;
}

.name {
  display: block;
}

.managed {
  display: none;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-subtle);
}

.team-row:is(:hover, :focus-within) .managed {
  display: block;
}

.row-actions {
  visibility: hidden;
}

.row:is(:hover, :focus-within) .row-actions,
.row-actions:has(form, .error) {
  visibility: visible;
}

.row-actions:has(form, .error) {
  flex: 1 0 100%;
}

.down {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  padding: var(--vr-space-1) var(--vr-space-2);
  font-size: var(--vr-font-size-sm);
  color: var(--vr-color-text-muted);
}

.alert {
  flex: none;
  color: var(--vr-status-crashed);
}

.down-text {
  flex: 1;
  min-width: 0;
}

.create {
  margin-top: var(--vr-space-1);
  padding-top: var(--vr-space-1);
  border-top: 1px solid var(--vr-color-border);
}

.create :deep(.actions) {
  width: 100%;
  justify-content: flex-start;
}

.create :deep(.create-trigger.p-button) {
  width: 100%;
  min-height: var(--vr-row-min);
  justify-content: flex-start;
  gap: 7px;
  padding: var(--vr-space-1) var(--vr-space-2);
  border-radius: var(--vr-radius-md);
  color: inherit;
  font-size: var(--vr-font-size-label);
  font-weight: 400;
}

.create :deep(.create-trigger.p-button:hover:not(:disabled)) {
  background: var(--vr-color-nav-hover);
}

:root[data-vr-viewport='phone'] .menu {
  min-width: 0;
  max-width: none;
  gap: 2px;
}

:root[data-vr-viewport='phone'] .utility-rows {
  margin-block-end: var(--vr-space-2);
  padding-block-end: 0;
  border-block-end: 0;
}

:root[data-vr-viewport='phone'] .row,
:root[data-vr-viewport='phone'] .heading.team,
:root[data-vr-viewport='phone'] .create {
  border-top: 0;
}

:root[data-vr-viewport='phone'] .create {
  margin-top: var(--vr-space-2);
  padding-top: 0;
}

:root[data-vr-viewport='phone'] .create :deep(.create-trigger.p-button) {
  min-height: var(--vr-size-control);
}

:root[data-vr-viewport='phone'] .row-actions {
  visibility: visible;
}

:root[data-vr-viewport='phone'] .row-actions :deep(button) {
  min-width: var(--vr-size-touch);
  min-height: var(--vr-size-touch);
}

:root[data-vr-viewport='phone'] .heading {
  padding: var(--vr-space-4) var(--vr-page-gutter) var(--vr-space-1);
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
  color: var(--vr-color-text);
}
</style>
