<script setup lang="ts">
import { computed, onMounted, watch } from 'vue';
import { VButton, VMessage } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { isDesktop } from '../../../bridge';
import { useHubAdmin } from '../../../entities/session';
import { useHubSignIn } from '../model/signIn';

const { me, pending, state } = useHubAdmin();
const member = computed(() => me.value?.id ?? pending.value);
const { providers, listError, waiting, signingOut, error, signedInWith, load, signIn, cancel, signOut } = useHubSignIn(member);

const joined = computed(() => state.value === 'member' || state.value === 'admin');
const signedIn = computed(() => state.value === 'pending' || (joined.value && signedInWith.value !== null));
const offered = computed(() => {
  if (state.value === 'loading' || state.value === 'pending') return [];
  return providers.value.filter((provider) => provider.name !== signedInWith.value);
});
const offeredInsecure = computed(() => offered.value.filter((provider) => provider.insecure_http));

onMounted(() => void load());
watch(state, (next, previous) => {
  if (previous === 'loading' || next === 'unreachable') void load();
});
</script>

<template>
  <div v-if="providers.length || listError || signedIn || error" class="sign-in" data-testid="hub-sign-in">
    <div v-if="signedIn" class="block" data-testid="hub-sign-in-held">
      <p class="muted" data-testid="hub-sign-in-provider">{{ signedInWith ? t('hub.signIn.with', { provider: signedInWith }) : t('hub.signIn.session') }}</p>
      <div>
        <VButton :label="t('hub.signIn.signOut')" size="small" severity="secondary" :loading="signingOut" :disabled="signingOut || waiting !== null" data-testid="hub-sign-out" @click="signOut" />
      </div>
    </div>
    <template v-if="offered.length">
      <p v-if="!isDesktop" class="muted" data-testid="hub-sign-in-desktop-only">{{ t('hub.signIn.desktopOnly') }}</p>
      <template v-else>
        <p class="muted">{{ t(joined ? 'hub.signIn.linkHint' : 'hub.signIn.hint') }}</p>
        <div class="providers">
          <VButton
            v-for="provider in offered"
            :key="provider.id"
            :label="t(joined ? 'hub.signIn.link' : 'hub.signIn.button', { provider: provider.name })"
            size="small"
            :severity="joined ? 'secondary' : undefined"
            :loading="waiting?.id === provider.id"
            :disabled="waiting !== null || signingOut"
            :data-testid="`hub-sign-in-${provider.id}`"
            @click="signIn(provider, joined)"
          />
        </div>
        <p v-for="provider in offeredInsecure" :key="`insecure-${provider.id}`" class="muted" :data-testid="`hub-sign-in-insecure-${provider.id}`">{{ t('hub.signIn.insecure', { provider: provider.name }) }}</p>
        <div v-if="waiting" class="waiting" role="status" data-testid="hub-sign-in-waiting">
          <p class="muted">{{ t('hub.signIn.waiting', { provider: waiting.name }) }}</p>
          <VButton :label="t('hub.signIn.cancel')" size="small" severity="secondary" text data-testid="hub-sign-in-cancel" @click="cancel" />
        </div>
      </template>
    </template>
    <VMessage v-if="listError" severity="warn" size="small" data-testid="hub-sign-in-list-error">{{ t('hub.signIn.listFailed', { error: listError }) }}</VMessage>
    <VMessage v-if="error" severity="error" size="small" data-testid="hub-sign-in-error">{{ t('hub.signIn.failed', { error }) }}</VMessage>
  </div>
</template>

<style scoped>
.sign-in {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
  min-width: 0;
}

.block {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-1);
  min-width: 0;
}

.muted {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.providers,
.waiting {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-2);
}
</style>
