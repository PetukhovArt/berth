<script setup lang="ts">
import { computed } from 'vue';
import type { DockviewPanelApi } from 'dockview-vue';
import { channelPanelId } from '../../../entities/session';
import { t } from '../../../shared/lib/i18n/i18n';
import { VButton, vTooltip } from '../../../shared/ui/kit';
import { ChannelView } from '../../../widgets/channel';
import { ChatComposer, composerDraftFor } from '../../../widgets/conversation';

const props = defineProps<{ channel: string; local?: boolean; panel?: DockviewPanelApi }>();
const draft = computed(() => composerDraftFor(channelPanelId(props.channel)));
</script>

<template>
  <ChannelView :key="channel" :channel="channel" :local="local" :panel="panel">
    <template #composer="{ posting, noting, sending, send, note }">
      <ChatComposer mode="channel" :panel-id="panel?.id" :composer-draft="draft" :send="send" :sending="sending" :send-disabled="!posting.ok" :input-label="t('attention.channel.placeholder')">
        <template #secondary="{ submit, disabled }">
          <VButton v-tooltip="noting.ok ? t('attention.channel.noteHint') : noting.reason" class="note" text severity="secondary" size="small" :disabled="disabled || !noting.ok" :label="t('attention.channel.note')" data-testid="channel-note-send" @click="submit(note)" />
        </template>
      </ChatComposer>
    </template>
  </ChannelView>
</template>

<style scoped>
.note { grid-area: 2 / 1 / 3 / 3; justify-self: start; }
@media (pointer: coarse) {
  .note { --vr-size-control: var(--vr-size-touch); }
  .note:disabled { display: none; }
}
</style>
