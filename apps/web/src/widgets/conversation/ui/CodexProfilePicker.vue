<script setup lang="ts">
import { computed, shallowRef, watch } from 'vue';
import { isDesktop } from '../../../bridge';
import { acknowledged, describeError, useBerth } from '../../../entities/session';
import { useAiAccounts } from '../../../shared/api/connectors/ai';
import { getSubscriptionProfileStatus, isCodexProfile, refreshSubscriptionProfile, useProviders } from '../../../shared/api/providers';
import { t } from '../../../shared/lib/i18n/i18n';
import { VButton, VDialog, VMessage, VSelect } from '../../../shared/ui/kit';

const props = defineProps<{ agentId: string; sending: boolean }>();
const berth = useBerth();
const ai = useAiAccounts();
const providers = useProviders();
const agent = computed(() => berth?.entities.value.agents.get(props.agentId));
const current = computed(() => agent.value?.acp_provider ?? 'codex');
const profiles = computed(() => providers.value.filter(({ id, enabled, archived }) => enabled && isCodexProfile(id) && (!archived || id === current.value)));
const visible = computed(() => isDesktop && agent.value?.kind === 'codex' && profiles.value.length > 0
  && (current.value === 'codex' || isCodexProfile(current.value)));
const busy = shallowRef(false);
const chosen = shallowRef<string | null>(null);
const error = shallowRef<string | null>(null);
const personal = computed(() => ai.accounts.value.find((row) => row.kind === 'codex'));
const accounts = computed(() => [
  { id: 'codex', label: t('settings.claudeAccounts.personal'), disabled: personal.value?.status !== 'signed_in' },
  ...profiles.value.map(({ id, name, archived }) => ({ id, label: archived ? name + ' · ' + t('settings.subscriptionAccounts.archived') : name, disabled: !!archived || !getSubscriptionProfileStatus(id)?.signed_in })),
]);

const targetAvailable = computed(() => chosen.value != null && chosen.value !== current.value && accounts.value.some(({ id, disabled }) => id === chosen.value && !disabled));

watch(visible, (ready) => { if (ready) void ai.load(); }, { immediate: true });
watch(profiles, (rows) => {
  if (!isDesktop) return;
  for (const { id } of rows) {
    if (!getSubscriptionProfileStatus(id)) void refreshSubscriptionProfile(id).catch(() => undefined);
  }
}, { immediate: true });

function select(value: string) {
  if (!value || value === current.value || !accounts.value.some(({ id, disabled }) => id === value && !disabled)) return;
  error.value = null;
  chosen.value = value;
}

async function switchAccount() {
  const target = chosen.value;
  if (!target || !targetAvailable.value || busy.value || props.sending) return;
  busy.value = true;
  error.value = null;
  try {
    await acknowledged({ SwitchCodexProfile: { agent: props.agentId, provider: target } });
    chosen.value = null;
  } catch (failure) {
    error.value = describeError(failure);
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <template v-if="visible">
    <VSelect
      :model-value="current"
      :options="accounts"
      option-label="label"
      option-value="id"
      option-disabled="disabled"
      :aria-label="t('settings.codexAccounts.account')"
      size="small"
      :disabled="sending || busy"
      data-testid="chat-codex-profile"
      @update:model-value="select"
    />
    <VDialog :visible="!!chosen" modal :header="t('settings.codexAccounts.switch')" @update:visible="show => { if (!show && !busy) chosen = null; }">
      <p>{{ t('settings.codexAccounts.switchHint') }}</p>
      <VMessage v-if="error" severity="error">{{ error }}</VMessage>
      <VMessage v-else-if="!targetAvailable" severity="warn">{{ t('agents.newSession.pickedProfileUnavailable') }}</VMessage>
      <div class="actions">
        <VButton type="button" size="small" severity="secondary" :label="t('common.cancel')" :disabled="busy" @click="chosen = null" />
        <VButton type="button" size="small" :label="t('settings.codexAccounts.switch')" :disabled="busy || sending || !targetAvailable" data-testid="chat-codex-profile-confirm" @click="switchAccount" />
      </div>
    </VDialog>
  </template>
</template>

<style scoped>
.actions { display: flex; justify-content: flex-end; gap: var(--vr-space-2); }
</style>
