<script setup lang="ts">
import { shallowRef } from 'vue';
import { ArchiveRestore, Trash2 } from '../../../shared/ui/icons';
import { VMessage, vTooltip, VIconButton } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { deleteAgent, unarchiveAgent, type SessionNode, useAction } from '../../../entities/session';
import SessionDeleteConfirm from './SessionDeleteConfirm.vue';
import HarnessIcon from '../../../shared/ui/HarnessIcon.vue';
import SessionLocation from './SessionLocation.vue';
const props = defineProps<{ session: SessionNode; workspace?: boolean; cursor?: boolean; mark?: string; where?: string | undefined }>();

const confirming = shallowRef(false);
const action = useAction();

function restore() {
  void action.run(() => unarchiveAgent(props.session.id));
}

async function confirmDelete() {
  if (await action.run(() => deleteAgent(props.session.id))) confirming.value = false;
}
</script>

<template>
  <div class="archived vr-reveal-host" :class="{ workspace }" data-testid="archived-row" :data-session-id="session.id" :data-busy="action.busy.value">
    <div class="line">
      <HarnessIcon v-if="workspace && mark" :harness="mark" :size="16" /><SessionLocation v-if="workspace && where" v-tooltip="{ value: `${session.name} · ${where}`, showDelay: 1000 }" class="name vr-truncate" :name="session.name" :where="where" workspace />
      <span v-else v-tooltip="{ value: where ? `${session.name} · ${where}` : session.name, showDelay: 1000 }" class="name vr-truncate">{{ session.name }}<span v-if="where" class="where"> · {{ where }}</span></span>
      <template v-if="!confirming">
        <VIconButton :tabindex="workspace && !cursor ? -1 : undefined" class="icon vr-reveal" :label="t('agents.session.restore')" :disabled="action.busy.value" data-testid="archived-restore" @click="restore">
          <template #icon><ArchiveRestore :size="14" /></template>
        </VIconButton>
        <VIconButton :tabindex="workspace && !cursor ? -1 : undefined" class="icon danger vr-reveal" :label="t('agents.session.deleteForever')" :disabled="action.busy.value" data-testid="archived-delete" @click="confirming = true">
          <template #icon><Trash2 :size="14" /></template>
        </VIconButton>
      </template>
    </div>
    <SessionDeleteConfirm v-if="confirming" :name="session.name" :busy="action.busy.value" @confirm="confirmDelete" @cancel="confirming = false" />
    <VMessage v-if="action.error.value" class="row-error" severity="error" data-testid="session-error">{{ action.error.value }}</VMessage>
  </div>
</template>

<style scoped src="./storedRow.css"></style>

<style scoped>
.workspace .line { height: auto; padding: var(--vr-space-1) var(--vr-space-2); }
.workspace:not(:hover, :focus-within) .icon { width: 0; }

.name {
  flex: 1;
  color: var(--vr-color-text-muted);
}

.where {
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-subtle);
}

:root:not([data-vr-viewport='phone']) .where { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }

.archived[data-busy='true'] .name {
  opacity: 0.6;
}
</style>
