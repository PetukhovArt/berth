<script setup lang="ts">
import { computed } from 'vue';
import { VMessage } from '../../../shared/ui/kit';
import { MessageSquare, SquareTerminal } from '../../../shared/ui/icons';
import { t } from '../../../shared/lib/i18n/i18n';
import type { MenuAction } from '../../../shared/lib/menuAction';
import { useProviders } from '../../../shared/api/providers';
import { otherBackend, setAgentBackend, useAction, useBerth } from '../../../entities/session';

const props = defineProps<{ agentId: string }>();
const emit = defineEmits<{ switched: [view: 'terminal' | 'chat'] }>();

const providers = useProviders();
const action = useAction();
const target = computed(() => {
  const agent = useBerth()?.entities.value.agents.get(props.agentId);
  return agent ? otherBackend(agent, providers.value) : null;
});
const label = computed(() => t(target.value === 'terminal' ? 'agents.session.openInTerminal' : 'agents.session.backToChat'));

async function run() {
  const next = target.value;
  if (next && await action.run(() => setAgentBackend(props.agentId, next))) emit('switched', next);
}

const item = computed<MenuAction | null>(() =>
  target.value
    ? { label: label.value, hint: t('agents.session.switchBackendHint'), icon: target.value === 'terminal' ? SquareTerminal : MessageSquare, testid: 'session-menu-switch-backend', disabled: action.busy.value, run }
    : null,
);
defineExpose({ item });
</script>

<template>
  <VMessage v-if="action.error.value" class="error" severity="error" size="small" closable data-testid="session-header-switch-backend-error" @close="action.clear()">{{ action.error.value }}</VMessage>
</template>

<style scoped>
.error {
  position: absolute;
  top: 100%;
  right: var(--vr-space-3);
  z-index: 6;
  width: 320px;
}
</style>
