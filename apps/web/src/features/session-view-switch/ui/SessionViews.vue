<script setup lang="ts">
import { computed, nextTick, shallowRef, useTemplateRef, watch } from 'vue';
import { joinAgentChannel, useBerth } from '../../../entities/session';
import { t } from '../../../shared/lib/i18n/i18n';
import { useIsPhone } from '../../../shared/ui/kit';
import { channelAgentOf, isAvailable, viewOf, viewProps, type SessionViewBinding, type SessionViewSlots } from '../model/sessionView';

const props = defineProps<{ panelId: string }>();
defineSlots<SessionViewSlots>();

const view = computed(() => viewOf(props.panelId));
const phone = useIsPhone();
const hasTerminal = computed(() => !phone.value && isAvailable(props.panelId, 'terminal'));
const shown = computed(() => view.value === 'terminal' || view.value === 'channel' ? null : viewProps(props.panelId, view.value));
const berth = useBerth();
const channelAgent = computed(() => view.value === 'channel' ? channelAgentOf(props.panelId) : null);
const channelWorktree = computed(() => channelAgent.value && berth?.entities.value.agents.get(channelAgent.value)?.worktree_id);
const channel = shallowRef<string | null>(null);
const joining = shallowRef(false);
watch([channelAgent, channelWorktree, () => berth?.readyEpoch.value], async ([agent], _, onCleanup) => {
  channel.value = null;
  joining.value = agent !== null;
  if (!agent) return;
  let current = true;
  onCleanup(() => { current = false; });
  const key = await joinAgentChannel(agent).catch(() => null);
  if (!current) return;
  channel.value = key;
  joining.value = false;
}, { immediate: true });
const terminalPane = useTemplateRef<HTMLElement>('terminalPane');
const unavailable = computed(() => {
  if (view.value === 'terminal') return !hasTerminal.value;
  if (view.value === 'channel') return !joining.value && !channel.value;
  return !shown.value;
});
const notice = computed(() => {
  if (view.value === 'terminal' && phone.value) {
    return t(isAvailable(props.panelId, 'chat') ? 'mobile.terminalOnDesktop' : 'mobile.noChat');
  }
  return t('agents.sessionView.unavailable', { view: t(`agents.sessionView.${view.value}`) });
});

watch(view, async (next, previous) => {
  if (next !== 'terminal' || previous === 'terminal') return;
  await nextTick();
  terminalPane.value?.querySelector<HTMLTextAreaElement>('.xterm-helper-textarea')?.focus();
});
</script>

<template>
  <div class="host" :data-view="view === 'terminal' ? 'session' : view">
    <div v-if="hasTerminal" v-show="view === 'terminal'" ref="terminalPane" class="pane"><slot name="terminal" /></div>
    <p v-if="unavailable" class="notice" role="status" :data-testid="view === 'terminal' && phone ? 'session-no-chat' : 'session-view-unavailable'">{{ notice }}</p>
    <slot v-if="view === 'channel' && channel" name="channel" :channel="channel" />
    <slot v-else-if="view !== 'channel' && shown" :name="view" v-bind="shown as SessionViewBinding" />
  </div>
</template>

<style scoped>
.notice {
  margin: auto;
  padding: var(--vr-space-4);
  color: var(--vr-color-text-muted);
  text-align: center;
}

.host {
  display: flex;
  flex-direction: column;
  height: 100%;
}

.pane,
:slotted(.pane) {
  flex: 1;
  min-height: 0;
}
</style>
