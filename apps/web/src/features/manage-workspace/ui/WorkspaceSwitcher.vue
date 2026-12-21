<script setup lang="ts">
import { computed, shallowRef, useTemplateRef } from 'vue';
import { ChevronDown, Layers, Users } from '../../../shared/ui/icons';
import { VButton, VDialog, VPopover, VRowButton, useIsPhone, vTooltip } from '../../../shared/ui/kit';
import { compareText, t } from '../../../shared/lib/i18n/i18n';
import { refreshTeamOrg, useBerth, useOpenTeamWorkspace, useOpenWorkspace } from '../../../entities/session';
import WorkspaceMenu from './WorkspaceMenu.vue';
import AddProjectDialog from './AddProjectDialog.vue';

const props = defineProps<{ console?: boolean; compact?: boolean }>();
const emit = defineEmits<{ console: [trigger: HTMLElement | undefined] }>();
const berth = useBerth();
const phone = useIsPhone();
const open = useOpenWorkspace();
const openTeam = useOpenTeamWorkspace();
const trigger = useTemplateRef<{ $el?: HTMLElement }>('trigger');
const popover = useTemplateRef<InstanceType<typeof VPopover>>('popover');
const page = shallowRef(false);
const choosingProjectWorkspace = shallowRef(false);
const projectWorkspace = shallowRef<string | null>(null);
let pendingProjectWorkspace: string | null = null;

const workspaces = computed(() => [...(berth?.entities.value.workspaces.values() ?? [])].sort((a, b) => compareText(a.name, b.name)));
const name = computed(() => {
  if (openTeam.value) return openTeam.value.name;
  const id = open.value;
  if (id) return berth?.entities.value.workspaces.get(id)?.name ?? '';
  return workspaces.value.length === 1 ? (workspaces.value[0]?.name ?? '') : t('titleBar.workspace.all');
});
const label = computed(() => (openTeam.value ? t('titleBar.workspace.teamLabel', { name: name.value }) : t('titleBar.workspace.label', { name: name.value })));

function toggle(event: Event) {
  void refreshTeamOrg();
  if (phone.value) page.value = true;
  else popover.value?.toggle(event);
}

function close() {
  page.value = false;
  popover.value?.hide();
}

function showConsole() {
  close();
  emit('console', trigger.value?.$el);
}

function showAddProject() {
  const local = !openTeam.value ? open.value ?? (workspaces.value.length === 1 ? workspaces.value[0]?.id : undefined) : undefined;
  close();
  if (local) projectWorkspace.value = local;
  else if (workspaces.value.length) choosingProjectWorkspace.value = true;
}

function chooseProjectWorkspace(id: string) {
  pendingProjectWorkspace = id;
  choosingProjectWorkspace.value = false;
}

function focusTrigger() { trigger.value?.$el?.focus({ preventScroll: true }); }

function finishChoosing() {
  const id = pendingProjectWorkspace;
  pendingProjectWorkspace = null;
  if (id) projectWorkspace.value = id;
  else focusTrigger();
}

function finishAdding() {
  projectWorkspace.value = null;
  focusTrigger();
}
</script>

<template>
  <template v-if="berth && workspaces.length">
    <VButton
      ref="trigger"
      v-tooltip="label"
      class="switcher" :class="{ compact: props.compact }"
      size="small"
      text
      severity="secondary"
      :aria-label="label"
      :aria-haspopup="phone ? 'dialog' : 'menu'"
      :data-team="openTeam ? 'true' : undefined"
      data-testid="titlebar-workspace"
      @click="toggle"
    >
      <Layers v-if="props.compact" :size="15" />
      <Users v-else-if="openTeam" class="mark" :size="12" :stroke-width="1.8" data-testid="titlebar-workspace-team" />
      <span v-if="!props.compact" class="name">{{ name }}</span>
      <ChevronDown v-if="!props.compact" :size="12" :stroke-width="1.8" />
    </VButton>
    <VPopover v-if="!phone" ref="popover">
      <WorkspaceMenu :console="props.console" @chosen="close" @console="showConsole" @add-project="showAddProject" />
    </VPopover>
    <VDialog v-else v-model:visible="page" modal :header="t('titleBar.workspace.page')" :draggable="false" data-testid="workspace-page">
      <WorkspaceMenu :console="props.console" @chosen="close" @console="showConsole" @add-project="showAddProject" />
    </VDialog>
    <VDialog v-model:visible="choosingProjectWorkspace" modal :header="t('titleBar.workspace.projectDestination')" :draggable="false" :style="{ width: 'min(24rem, 94vw)' }" data-testid="workspace-add-project-target" @after-hide="finishChoosing">
      <VRowButton v-for="workspace in workspaces" :key="workspace.id" data-testid="workspace-add-project-target-option" @click="chooseProjectWorkspace(workspace.id)">
        <template #leading><Layers :size="14" /></template>{{ workspace.name }}
      </VRowButton>
    </VDialog>
    <AddProjectDialog v-if="projectWorkspace" :workspace-id="projectWorkspace" @added="finishAdding" @close="finishAdding" />
  </template>
</template>

<style scoped>
.switcher {
  gap: var(--vr-space-1);
  max-width: 180px;
}

.switcher.compact { padding-inline: var(--vr-space-1); min-width: 28px; justify-content: center; }

.mark {
  flex: none;
  color: var(--vr-color-text-muted);
}

.name {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
</style>
