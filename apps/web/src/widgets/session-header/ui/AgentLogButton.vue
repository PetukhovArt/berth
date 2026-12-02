<script setup lang="ts">
import { computed, ref, useTemplateRef, watch } from 'vue';
import { Bot } from '../../../shared/ui/icons';
import { VPopover } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { toggleAt, type MenuAction } from '../../../shared/lib/menuAction';
import { readAcpAgentLog } from '../../../shared/api/providers';
import { agentLogFor } from '../../../shared/model/agentLog';
import { describeError } from '../../../entities/session';

const props = defineProps<{ agentId: string; anchor: HTMLElement | null }>();

const open = ref(false);
const popover = useTemplateRef<InstanceType<typeof VPopover>>('popover');
const text = ref<string | null>(null);

async function opened() {
  open.value = true;
  agentLogFor.value = props.agentId;
  text.value = null;
  try {
    text.value = await readAcpAgentLog(props.agentId);
  } catch (failure) {
    text.value = describeError(failure);
  }
}

function closed() {
  open.value = false;
  if (agentLogFor.value === props.agentId) agentLogFor.value = null;
}

const item = computed<MenuAction>(() => ({ label: t('agents.sessionView.chatAgentLog'), icon: Bot, testid: 'session-menu-agent-log', run: (target) => toggleAt(popover.value, target) }));
defineExpose({ item });

watch(agentLogFor, (value) => {
  if (value === props.agentId && !open.value && props.anchor) popover.value?.show({ currentTarget: props.anchor } as unknown as Event);
  else if (value !== props.agentId && open.value) popover.value?.hide();
});
</script>

<template>
  <VPopover ref="popover" @show="opened" @hide="closed">
    <div class="panel" data-testid="chat-agent-log">
      <span class="heading">{{ t('agents.sessionView.chatAgentLog') }}</span>
      <pre class="text mono" data-testid="chat-agent-log-text">{{ text === null ? '' : text || t('agents.sessionView.chatAgentLogEmpty') }}</pre>
    </div>
  </VPopover>
</template>

<style scoped>
.panel {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
  width: min(560px, 80vw);
}

.heading {
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
}

.text {
  max-height: 320px;
  margin: 0;
  overflow: auto;
  font-size: var(--vr-font-size-2xs);
  white-space: pre-wrap;
  color: var(--vr-color-text-muted);
}
</style>
