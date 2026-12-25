<script setup lang="ts">
import { computed, shallowRef, useTemplateRef } from 'vue';
import { Archive, Trash2 } from '../../../shared/ui/icons';
import { VContextMenu, VMessage, VMiddleTruncate, VRowButton, useIsPhone, vTooltip, VIconButton } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { archiveAgent, deleteAgent, unarchiveAgent, type SessionNode, StatusIcon, useAction, useSessionDock } from '../../../entities/session';
import HarnessIcon from '../../../shared/ui/HarnessIcon.vue';
import { sessionMarkActions } from '../../../features/work-tree';
import SessionLocation from './SessionLocation.vue';
import SessionDeleteConfirm from './SessionDeleteConfirm.vue';
const props = defineProps<{ session: SessionNode; where?: string | undefined; ambiguous?: boolean; workspace?: boolean; cursor?: boolean; mark?: string; shown?: string; when?: string }>();
const phone = useIsPhone();
const providerMark = computed(() => props.mark ?? props.session.limitKind ?? props.session.kind);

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
  <div class="ended vr-reveal-host" :class="{ timed: when || workspace, located: where && (!phone || ambiguous), workspace }" data-testid="ended-row" :data-session-id="session.id" :data-busy="action.busy.value">
    <div class="line">
      <VRowButton :tabindex="workspace ? -1 : undefined" v-tooltip="{ value: where ? `${session.name} · ${where}` : session.name, showDelay: 1000 }" class="open" :disabled="action.busy.value" data-testid="ended-open" @click="open" @contextmenu.prevent="marks?.show($event)">
        <template #leading><HarnessIcon v-if="(phone || workspace) && providerMark" :harness="providerMark" :size="16" /><StatusIcon v-else tone="ended" /></template>
        <SessionLocation v-if="where && (!phone || ambiguous)" :name="shown ?? session.name" :where="where" :workspace="workspace" />
        <span v-else-if="phone" class="vr-truncate">{{ shown ?? session.name }}</span>
        <VMiddleTruncate v-else :text="shown ?? session.name" />
        <template v-if="when" #trailing><span class="when" data-testid="ended-when">{{ when }}</span></template>
      </VRowButton>
      <template v-if="!confirming">
        <VIconButton :tabindex="workspace && !cursor ? -1 : undefined" class="icon vr-reveal" :label="t('agents.session.archive')" :disabled="action.busy.value" data-testid="ended-archive" @click="archive">
          <template #icon><Archive :size="14" /></template>
        </VIconButton>
        <VIconButton :tabindex="workspace && !cursor ? -1 : undefined" class="icon danger vr-reveal" :label="t('agents.session.deleteForever')" :disabled="action.busy.value" data-testid="ended-delete" @click="confirming = true">
          <template #icon><Trash2 :size="14" /></template>
        </VIconButton>
      </template>
    </div>
    <VContextMenu ref="marks" :model="markItems">
      <template #item="{ item, props: itemProps }"><a v-bind="itemProps.action" :data-testid="`ended-menu-${item.key}`">{{ item.label }}</a></template>
    </VContextMenu>
    <SessionDeleteConfirm v-if="confirming" :name="session.name" :busy="action.busy.value" @confirm="confirmDelete" @cancel="confirming = false" />
    <VMessage v-if="action.error.value" class="row-error" severity="error" data-testid="session-error">{{ action.error.value }}</VMessage>
  </div>
</template>

<style scoped src="./storedRow.css"></style>

<style scoped>
.workspace .line { padding-inline: 0; }

.located .line {
  height: auto;
  min-height: max(28px, var(--vr-row-min));
}

.when {
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-subtle);
}

.timed:not(:hover, :focus-within) .icon,
.timed:is(:hover, :focus-within) .when {
  display: none;
}
</style>
