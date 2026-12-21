<script setup lang="ts">
import { shallowRef } from 'vue';
import { invoke } from '../../../bridge';
import { useSettings } from '../../../shared/config/settings/store';
import { useScope, visibleInterval } from '../../../shared/lib/scope';
import { t } from '../../../shared/lib/i18n/i18n';
import { VDialog } from '../../../shared/ui/kit';
import DialogActions from '../../../shared/ui/DialogActions.vue';

type AccessRequest = { id: string; address: string; code: string };
const request = shallowRef<AccessRequest | null>(null);
const settings = useSettings();
const busy = shallowRef(false);
const scope = useScope();

visibleInterval(scope, 1500, async () => {
  if (busy.value || (!request.value && !settings.values.value['remote.enabled'])) return;
  const previous = request.value;
  const next = await scope.load(invoke<AccessRequest | null>('remote_access_request'));
  if (!busy.value && request.value === previous) request.value = next;
});

async function decide(allow: boolean) {
  if (!request.value || busy.value) return;
  busy.value = true;
  try {
    await invoke('remote_decide_access', { id: request.value.id, allow });
    request.value = null;
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <VDialog v-if="request" :key="request.id" visible modal :header="t('remote.access.title')" :style="{ width: '420px', maxWidth: '95vw' }" @update:visible="!$event && decide(false)">
    <p>{{ t('remote.access.prompt', { address: request.address }) }}</p>
    <strong class="code" data-testid="remote-access-code">{{ request.code }}</strong>
    <DialogActions :confirm-label="t('remote.access.allow')" :cancel-label="t('remote.access.deny')" :busy="busy" focus="cancel" cancel-testid="remote-access-deny" confirm-testid="remote-access-allow" @cancel="decide(false)" @confirm="decide(true)" />
  </VDialog>
</template>

<style scoped>
.code {
  display: block;
  margin: var(--vr-space-4) 0;
  font: 600 2em var(--vr-font-mono);
  letter-spacing: .12em;
  text-align: center;
}
</style>
