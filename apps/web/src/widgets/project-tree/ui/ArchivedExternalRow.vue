<script setup lang="ts">
import { ArchiveRestore } from '../../../shared/ui/icons';
import { VMessage, VMiddleTruncate, VRowButton, vTooltip, VIconButton } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { primaryPressed } from '../../../shared/lib/platform';
import { unarchiveExternal, type ExternalSession, HarnessIcon, useAction } from '../../../entities/session';
import SessionLocation from './SessionLocation.vue';
const props = defineProps<{ session: ExternalSession; where?: string; workspace?: boolean; cursor?: boolean }>();
const emit = defineEmits<{ open: [split: boolean] }>();

const action = useAction();

function restore() {
  void action.run(() => unarchiveExternal(props.session));
}
</script>

<template>
  <div class="archived vr-reveal-host" :class="{ workspace }" data-testid="archived-external-row" :data-session-id="session.id" :data-harness="session.harness" :data-busy="action.busy.value">
    <div class="line">
      <VRowButton :tabindex="workspace ? -1 : undefined" v-tooltip="{ value: [session.title, where, session.cwd, session.branch].filter(Boolean).join('\n'), showDelay: 1000 }" class="open" data-testid="archived-external-open" @click="emit('open', primaryPressed($event))">
        <template #leading><HarnessIcon :harness="session.harness" :size="workspace ? 16 : 12" /></template>
        <SessionLocation v-if="workspace && where" :where="where" :name="session.title" workspace /><VMiddleTruncate v-else :text="session.title" />
      </VRowButton>
      <VIconButton :tabindex="workspace && !cursor ? -1 : undefined" class="icon vr-reveal" :label="t('agents.session.restore')" :disabled="action.busy.value" data-testid="archived-external-restore" @click="restore">
        <template #icon><ArchiveRestore :size="14" /></template>
      </VIconButton>
    </div>
    <VMessage v-if="action.error.value" class="row-error" severity="error" data-testid="archived-external-error">{{ action.error.value }}</VMessage>
  </div>
</template>

<style scoped src="./storedRow.css"></style>

<style scoped>
.workspace .line { height: auto; padding-inline: 0; }

.archived[data-busy='true'] .open {
  opacity: 0.6;
}
</style>
