<script setup lang="ts">
import { computed, shallowRef, useTemplateRef } from 'vue';
import { Archive, Trash2 } from '../../../shared/ui/icons';
import { VButton, VContextMenu, VMessage, VMiddleTruncate, VRowButton, vTooltip } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { archiveAgent, deleteAgent, unarchiveAgent, type SessionNode, StatusIcon, useAction, useSessionDock } from '../../../entities/session';
import HarnessIcon from '../../../shared/ui/HarnessIcon.vue';
import { sessionMarkActions } from '../../../features/work-tree';
import SessionLocation from './SessionLocation.vue';
import SessionDeleteConfirm from './SessionDeleteConfirm.vue';
const props = defineProps<{ session: SessionNode; where?: string | undefined; workspace?: boolean; cursor?: boolean; mark?: string; shown?: string; when?: string }>();

const dock = useSessionDock();
const marks = useTemplateRef<InstanceType<typeof VContextMenu>>('marks');
const markItems = computed(() => sessionMarkActions(props.session));
const confirming = shallowRef(false);
const action = useAction();

async function open() {
  if (await action.run(() => unarchiveAgent(props.session.id))) dock.openWhenListed(props.session.ref);
}

function archive() {
  void action.run(() => archiveAgent(props.session.id));
}

async function confirmDelete() {
  if (await action.run(() => deleteAgent(props.session.id))) confirming.value = false;
}
</script>

<template>
  <div class="ended" :class="{ timed: when || workspace, located: where, workspace }" data-testid="ended-row" :data-session-id="session.id" :data-busy="action.busy.value">
    <div class="line">
      <VRowButton :tabindex="workspace ? -1 : undefined" v-tooltip="{ value: where ? `${session.name} · ${where}` : session.name, showDelay: 1000 }" class="open" :disabled="action.busy.value" data-testid="ended-open" @click="open" @contextmenu.prevent="marks?.show($event)">
        <template #leading><HarnessIcon v-if="workspace && mark" :harness="mark" :size="16" /><StatusIcon v-else tone="ended" /></template>
        <SessionLocation v-if="where" :name="shown ?? session.name" :where="where" :workspace="workspace" />
        <VMiddleTruncate v-else :text="shown ?? session.name" />
        <template v-if="when" #trailing><span class="when" data-testid="ended-when">{{ when }}</span></template>
      </VRowButton>
      <template v-if="!confirming">
        <VButton :tabindex="workspace && !cursor ? -1 : undefined" v-tooltip="t('agents.session.archive')" class="icon vr-reveal" text severity="secondary" size="small" :aria-label="t('agents.session.archive')" :disabled="action.busy.value" data-testid="ended-archive" @click="archive">
          <template #icon><Archive :size="14" /></template>
        </VButton>
        <VButton :tabindex="workspace && !cursor ? -1 : undefined" v-tooltip="t('agents.session.deleteForever')" class="icon danger vr-reveal" text severity="secondary" size="small" :aria-label="t('agents.session.deleteForever')" :disabled="action.busy.value" data-testid="ended-delete" @click="confirming = true">
          <template #icon><Trash2 :size="14" /></template>
        </VButton>
      </template>
    </div>
    <VContextMenu ref="marks" :model="markItems">
      <template #item="{ item, props: itemProps }"><a v-bind="itemProps.action" :data-testid="`ended-menu-${item.key}`">{{ item.label }}</a></template>
    </VContextMenu>
    <SessionDeleteConfirm v-if="confirming" :name="session.name" :busy="action.busy.value" @confirm="confirmDelete" @cancel="confirming = false" />
    <VMessage v-if="action.error.value" class="row-error" severity="error" size="small" data-testid="session-error">{{ action.error.value }}</VMessage>
  </div>
</template>

<style scoped>
.workspace .line { padding-inline: 0; }
.line {
  display: flex;
  align-items: center;
  gap: var(--vr-space-1);
  height: max(28px, var(--vr-row-min));
  padding: 0 4px 0 var(--vr-space-6);
  font-size: var(--vr-font-size-label);
}

.open {
  flex: 1;
  color: var(--vr-color-text-muted);
}

.open:hover {
  color: var(--vr-color-text);
}

.located .line {
  height: auto;
  min-height: max(28px, var(--vr-row-min));
}

.when {
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-subtle);
}

.icon {
  flex: none;
  width: 22px;
  height: 22px;
  opacity: 0;
}

.ended:hover .icon,
.icon:focus-visible {
  opacity: 1;
}

.timed:not(:hover, :focus-within) .icon,
.timed:is(:hover, :focus-within) .when {
  display: none;
}

.icon.danger:not(:disabled):hover {
  color: var(--vr-color-danger);
}

.icon:disabled {
  opacity: 0.4;
}

.row-error {
  margin: 0 var(--vr-space-2) var(--vr-space-1) var(--vr-space-5);
}
</style>
