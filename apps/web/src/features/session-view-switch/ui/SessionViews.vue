<script setup lang="ts">
import { computed, nextTick, useTemplateRef, watch } from 'vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { useIsPhone } from '../../../shared/ui/kit';
import { isAvailable, viewOf, viewProps, type SessionViewBinding, type SessionViewSlots } from '../model/sessionView';

const props = defineProps<{ panelId: string }>();
defineSlots<SessionViewSlots>();

const view = computed(() => viewOf(props.panelId));
const phone = useIsPhone();
const hasTerminal = computed(() => !phone.value && isAvailable(props.panelId, 'terminal'));
const shown = computed(() => (view.value === 'terminal' ? null : viewProps(props.panelId, view.value)));
const terminalPane = useTemplateRef<HTMLElement>('terminalPane');
const unavailable = computed(() => view.value === 'terminal' ? !hasTerminal.value : !shown.value);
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
    <slot v-if="shown" :name="view" v-bind="shown as SessionViewBinding" />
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
