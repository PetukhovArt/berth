<script setup lang="ts">
import { computed, shallowRef, useTemplateRef } from 'vue';
import { ChevronDown, Layers, Users } from '../../../shared/ui/icons';
import { VButton, VDialog, VPopover, VRowButton, useIsPhone, vTooltip } from '../../../shared/ui/kit';
import PhoneSheet from '../../../shared/ui/PhoneSheet.vue';
import { compareText, t } from '../../../shared/lib/i18n/i18n';
import { refreshTeamOrg, useBerth, useOpenTeamWorkspace, useOpenWorkspace } from '../../../entities/session';
import WorkspaceMenu from './WorkspaceMenu.vue';
import AddProjectDialog from './AddProjectDialog.vue';

const props = defineProps<{ console?: boolean; compact?: boolean; inDrawer?: boolean }>();
const emit = defineEmits<{ console: [trigger: HTMLElement | undefined]; added: [workspace: string] }>();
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
let openingOverlay = false;

const workspaces = computed(() => [...(berth?.entities.value.workspaces.values() ?? [])].sort((a, b) => compareText(a.name, b.name)));
const name = computed(() => {
  if (openTeam.value) return openTeam.value.name;
  const id = open.value;
  if (id) return berth?.entities.value.workspaces.get(id)?.name ?? '';
  return workspaces.value.length === 1 ? (workspaces.value[0]?.name ?? '') : t('titleBar.workspace.all');
});
const filtered = computed(() => !!openTeam.value || (workspaces.value.length > 1 && !!open.value));
const destination = computed(() => {
  const title = t('titleBar.workspace.projectDestination');
  return phone.value
    ? { modelValue: choosingProjectWorkspace.value, title: t('titleBar.workspace.page'), label: title }
    : { visible: choosingProjectWorkspace.value, header: title, modal: true, draggable: false, style: { width: 'min(24rem, 94vw)' } };
});
const label = computed(() => (openTeam.value ? t('titleBar.workspace.teamLabel', { name: name.value }) : t('titleBar.workspace.label', { name: name.value })));

function toggle(event: Event) {
  void refreshTeamOrg();
  if (props.inDrawer) page.value = !page.value;
  else if (phone.value) page.value = true;
  else popover.value?.toggle(event);
}

function close() {
  page.value = false;
  popover.value?.hide();
}

function showConsole() {
  openingOverlay = true;
  close();
  emit('console', trigger.value?.$el);
}

function showAddProject(workspace?: string) {
  const local = workspace ?? (!openTeam.value ? open.value ?? (workspaces.value.length === 1 ? workspaces.value[0]?.id : undefined) : undefined);
  openingOverlay = !!local || workspaces.value.length > 0;
  close();
  if (local) projectWorkspace.value = local;
  else if (workspaces.value.length) choosingProjectWorkspace.value = true;
}

defineExpose({ showAddProject });

function finishSheetHide() {
  const skip = openingOverlay || !!projectWorkspace.value || choosingProjectWorkspace.value;
  openingOverlay = false;
  if (!skip) focusTrigger();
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

function finishAdding(added: boolean) {
  if (added && projectWorkspace.value) emit('added', projectWorkspace.value);
  projectWorkspace.value = null;
  focusTrigger();
}
</script>

<template>
  <template v-if="berth && workspaces.length">
    <VButton
      ref="trigger"
      v-tooltip="label"
      class="switcher" :class="{ compact: props.compact, 'drawer-switcher': props.inDrawer }"
      size="small"
      text
      severity="secondary"
      :aria-label="label"
      :aria-haspopup="props.inDrawer || phone ? 'dialog' : 'menu'"
      :aria-expanded="props.inDrawer || phone ? page : undefined"
      :data-team="openTeam ? 'true' : undefined"
      :data-testid="props.inDrawer ? 'mobile-workspace' : 'titlebar-workspace'"
      @click="toggle"
    >
      <template v-if="props.compact">
        <Users v-if="openTeam" :size="16" aria-hidden="true" :data-testid="props.inDrawer ? undefined : 'titlebar-workspace-team'" />
        <Layers v-else :size="16" aria-hidden="true" />
        <span v-if="props.inDrawer && filtered" class="workspace-dot" aria-hidden="true" data-testid="mobile-workspace-filtered" />
      </template>
      <Users v-else-if="openTeam" class="mark" :size="props.inDrawer ? 16 : 12" :stroke-width="1.8" aria-hidden="true" data-testid="titlebar-workspace-team" />
      <Layers v-else-if="props.inDrawer" class="mark" :size="16" :stroke-width="1.8" aria-hidden="true" />
      <span v-if="!props.compact" class="name vr-truncate">{{ name }}</span>
      <ChevronDown v-if="!props.compact" class="chevron" :size="props.inDrawer ? 14 : 12" :stroke-width="props.inDrawer ? 2 : 1.8" aria-hidden="true" />
    </VButton>
    <PhoneSheet v-if="props.inDrawer || phone" v-model="page" :label="t('titleBar.workspace.page')" :title="t('titleBar.workspace.page')" :subtitle="props.compact ? name : undefined" close-testid="workspace-sheet-close" data-testid="workspace-page" @after-hide="finishSheetHide">
      <WorkspaceMenu :console="props.console" @chosen="close()" @console="showConsole" @add-project="showAddProject" />
    </PhoneSheet>
    <VPopover v-else ref="popover">
      <WorkspaceMenu :console="props.console" @chosen="close" @console="showConsole" @add-project="showAddProject" />
    </VPopover>
    <component :is="phone ? PhoneSheet : VDialog" v-bind="destination" data-testid="workspace-add-project-target"
      @update:visible="choosingProjectWorkspace = $event" @update:model-value="choosingProjectWorkspace = $event" @after-hide="finishChoosing">
      <VRowButton v-for="workspace in workspaces" :key="workspace.id" data-testid="workspace-add-project-target-option" @click="chooseProjectWorkspace(workspace.id)">
        <template #leading><Layers :size="14" /></template>{{ workspace.name }}
      </VRowButton>
    </component>
    <AddProjectDialog v-if="projectWorkspace" :workspace-id="projectWorkspace" :hint="props.inDrawer ? berth.entities.value.workspaces.get(projectWorkspace)?.name : undefined" @added="finishAdding(true)" @close="finishAdding(false)" />
  </template>
</template>

<style scoped>
.switcher {
  gap: var(--vr-space-1);
  max-width: 180px;
}

.switcher.compact { padding-inline: var(--vr-space-1); min-width: 28px; justify-content: center; }

.switcher.drawer-switcher {
  position: relative;
  flex: 0 0 auto;
  width: 100%;
  min-width: 0;
  max-width: none;
  min-height: var(--vr-size-touch);
  justify-content: flex-start;
  padding: 0 var(--vr-space-3);
  gap: var(--vr-space-2);
  color: var(--vr-mobile-drawer-text);
  font-size: var(--vr-font-size-label);
  font-weight: 500;
}

.switcher.drawer-switcher.compact {
  width: var(--vr-size-touch);
  height: var(--vr-size-touch);
  min-width: var(--vr-size-touch);
  min-height: var(--vr-size-touch);
  padding: 0;
  justify-content: center;
  border-radius: var(--vr-radius-full);
}

.workspace-dot {
  position: absolute;
  inset-block-start: 8px;
  inset-inline-end: 9px;
  width: 5px;
  height: 5px;
  border-radius: 50%;
  background: var(--vr-mobile-cta-bg);
}

.switcher.drawer-switcher .name {
  flex: 1 1 auto;
  min-width: 0;
  text-align: left;
  color: var(--vr-mobile-drawer-text);
}

.switcher.drawer-switcher .mark,
.switcher.drawer-switcher .chevron {
  flex: none;
  color: color-mix(in srgb, var(--vr-mobile-drawer-text) 78%, transparent);
}

.switcher.drawer-switcher[data-team='true'] .mark {
  color: var(--vr-mobile-drawer-text);
}

.mark {
  flex: none;
  color: var(--vr-color-text-muted);
}

</style>
