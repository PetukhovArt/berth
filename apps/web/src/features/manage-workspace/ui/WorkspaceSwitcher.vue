<script setup lang="ts">
import { computed, shallowRef, useTemplateRef } from 'vue';
import { ChevronDown, Users } from '../../../shared/ui/icons';
import { VButton, VDialog, VPopover, useIsPhone, vTooltip } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { refreshTeamOrg, useBerth, useOpenTeamWorkspace, useOpenWorkspace } from '../../../entities/session';
import WorkspaceMenu from './WorkspaceMenu.vue';

const berth = useBerth();
const phone = useIsPhone();
const open = useOpenWorkspace();
const openTeam = useOpenTeamWorkspace();
const popover = useTemplateRef<InstanceType<typeof VPopover>>('popover');
const page = shallowRef(false);

const workspaces = computed(() => [...(berth?.entities.value.workspaces.values() ?? [])]);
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
</script>

<template>
  <template v-if="berth && workspaces.length">
    <VButton
      v-tooltip="label"
      class="switcher"
      size="small"
      text
      severity="secondary"
      :aria-label="label"
      :aria-haspopup="phone ? 'dialog' : 'menu'"
      :data-team="openTeam ? 'true' : undefined"
      data-testid="titlebar-workspace"
      @click="toggle"
    >
      <Users v-if="openTeam" class="mark" :size="12" :stroke-width="1.8" data-testid="titlebar-workspace-team" />
      <span class="name">{{ name }}</span>
      <ChevronDown :size="12" :stroke-width="1.8" />
    </VButton>
    <VPopover v-if="!phone" ref="popover">
      <WorkspaceMenu @chosen="close" />
    </VPopover>
    <VDialog v-else v-model:visible="page" modal :header="t('titleBar.workspace.page')" :draggable="false" data-testid="workspace-page">
      <WorkspaceMenu @chosen="close" />
    </VDialog>
  </template>
</template>

<style scoped>
.switcher {
  gap: var(--vr-space-1);
  max-width: 180px;
}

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
