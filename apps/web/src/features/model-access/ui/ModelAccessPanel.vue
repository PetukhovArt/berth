<script setup lang="ts">
import { computed } from 'vue';
import { VButton, VMessage } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { useMay, useTeamOrg, type HubAccess } from '../../../entities/session';
import { useModelAccess } from '../model/modelAccess';
import AccessPolicies from './AccessPolicies.vue';
import AccessAccounts from './AccessAccounts.vue';
import HubUsage from './HubUsage.vue';

const TEAM = 'team';
const STALE_MS = 5 * 60 * 1000;

const access = useModelAccess();
const org = useTeamOrg();
const mayManage = useMay('models.manage');

const hubs = computed(() => access.hubs.value ?? []);
const manages = (entry: HubAccess) => entry.hub !== TEAM || mayManage.value.ok;
const minutes = (ms: number) => Math.max(1, Math.round(ms / 60000));
</script>

<template>
  <section class="access" data-testid="model-access-panel">
    <h2 class="title">{{ t('access.settings.title') }}</h2>
    <VMessage v-if="access.failure.value" severity="error" size="small" data-testid="model-access-error">{{ access.failure.value }}</VMessage>
    <p v-else-if="!access.hubs.value" class="muted" role="status">{{ t('access.settings.loading') }}</p>
    <div v-for="entry in hubs" :key="entry.hub" class="hub" :data-testid="`model-access-hub-${entry.hub}`">
      <h3 class="head">{{ entry.hub === TEAM ? t('access.settings.team', { host: org?.host ?? '' }) : t('access.settings.personal') }}</h3>
      <p v-if="entry.hub !== TEAM" class="muted">{{ t('access.settings.personalHint') }}</p>
      <template v-if="!entry.models">
        <VMessage severity="info" size="small" :data-testid="`model-access-none-${entry.hub}`">{{ t('access.settings.noView') }}</VMessage>
        <div><VButton :label="t('common.retry')" size="small" severity="secondary" @click="access.refresh" /></div>
      </template>
      <template v-else>
        <VMessage v-if="entry.ageMs !== null && entry.ageMs > STALE_MS" severity="warn" size="small" :data-testid="`model-access-stale-${entry.hub}`">{{ t('access.settings.stale', { minutes: minutes(entry.ageMs) }) }}</VMessage>
        <VMessage v-if="entry.hub === TEAM && !entry.models.keepsSecrets && manages(entry)" severity="warn" size="small" data-testid="model-access-no-key">{{ t('access.settings.noKey') }}</VMessage>
        <AccessPolicies v-if="entry.hub === TEAM" :hub="entry.hub" :models="entry.models" :workspaces="org?.workspaces ?? []" :manage="manages(entry)" :access="access" />
        <AccessAccounts :hub="entry.hub" :models="entry.models" :manage="manages(entry)" :access="access" />
        <HubUsage v-if="entry.models.accounts.length" :hub="entry.hub" />
      </template>
    </div>
  </section>
</template>

<style scoped>
.access {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
  min-width: 0;
  max-width: 47.5rem;
  padding: var(--vr-space-2) 0;
}

.title {
  margin: 0;
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
}

.hub {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
  min-width: 0;
}

.head {
  margin: 0;
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
}

.muted {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}
</style>
