<script setup lang="ts">
import ProfileDefaults from './ProfileDefaults.vue';
import { computed, onMounted, onUnmounted, shallowRef, watch } from 'vue';
import { getSubscriptionProfileStatus, profileFamily, refreshSubscriptionProfile, saveSubscriptionProfile, setSubscriptionProfileArchived, subscriptionProfileLoginCommand, useProviders, type SubscriptionFamily } from '../../../shared/api/providers';
import { copyText } from '../../../shared/lib/atlassian';
import { t } from '../../../shared/lib/i18n/i18n';
import { VButton, VDialog, VInputText, VMessage, vTooltip } from '../../../shared/ui/kit';
import { Archive, ArchiveRestore, Pencil } from '../../../shared/ui/icons';

const props = defineProps<{ family: SubscriptionFamily }>();
const providers = useProviders();
const profiles = computed(() => providers.value.filter(({ id }) => profileFamily(id) === props.family));
const edit = shallowRef<{ id: string | null } | null>(null);
const name = shallowRef('');
const login = shallowRef<{ id: string; command: string } | null>(null);
const busy = shallowRef(false);
const error = shallowRef(false);
const copied = shallowRef(false);

function refresh() {
  void Promise.allSettled(profiles.value.map(({ id }) => refreshSubscriptionProfile(id)));
}

watch(profiles, refresh, { immediate: true });
onMounted(() => window.addEventListener('focus', refresh));
onUnmounted(() => window.removeEventListener('focus', refresh));

async function task(run: () => Promise<void>) {
  if (busy.value) return;
  busy.value = true;
  error.value = false;
  try { await run(); } catch { error.value = true; } finally { busy.value = false; }
}

function editProfile(id: string | null, label = '') {
  name.value = label;
  error.value = false;
  edit.value = { id };
}

defineExpose({ addProfile: () => editProfile(null), busy, family: computed(() => props.family) });

function save() {
  const row = edit.value;
  if (!row || !name.value.trim()) return;
  void task(async () => {
    const id = await saveSubscriptionProfile(props.family, row.id, name.value);
    edit.value = null;
    await refreshSubscriptionProfile(id);
  });
}

function archiveProfile(id: string, archived: boolean) {
  void task(async () => {
    await setSubscriptionProfileArchived(id, archived);
    edit.value = null;
  });
}

function signIn(id: string) {
  void task(async () => {
    copied.value = false;
    login.value = { id, command: await subscriptionProfileLoginCommand(id) };
  });
}

function copy() {
  const command = login.value?.command;
  if (command) void task(async () => {
    await copyText(command);
    copied.value = true;
  });
}

function finish() {
  const id = login.value?.id;
  if (id) void task(async () => {
    await refreshSubscriptionProfile(id);
    if (getSubscriptionProfileStatus(id)?.signed_in) login.value = null;
  });
}

function state(id: string) {
  const status = getSubscriptionProfileStatus(id);
  return {
    active: status?.signed_in === true,
    label: status ? t(status.signed_in ? 'settings.claudeAccounts.signedIn' : 'settings.claudeAccounts.signedOut') : t('connectors.ai.status.unchecked'),
    details: [status?.email, status?.plan].filter(Boolean).join(' · '),
  };
}
</script>

<template>
  <div class="profiles" :data-testid="`${family}-profiles`">
    <VMessage v-if="error && !edit && !login" severity="error">{{ t('settings.subscriptionAccounts.error') }}</VMessage>
    <div v-for="profile in profiles" :key="profile.id" class="profile" :data-testid="`${family}-profile-row`">
      <b v-if="profile.archived" class="name">{{ profile.name }}</b>
      <ProfileDefaults v-else :id="profile.id" :label="profile.name" class="profile-picker" />
      <span class="status" :data-active="!profile.archived && state(profile.id).active">{{ profile.archived ? t('settings.subscriptionAccounts.archived') : state(profile.id).label }}</span>
      <span v-if="!profile.archived && state(profile.id).details" class="identity" v-tooltip="state(profile.id).details">{{ state(profile.id).details }}</span>
      <div class="actions">
        <VButton v-if="profile.archived" size="small" severity="secondary" outlined :label="t('settings.subscriptionAccounts.restore')" :disabled="busy" :data-testid="`${family}-profile-restore`" @click="archiveProfile(profile.id, false)">
          <template #icon><ArchiveRestore :size="14" aria-hidden="true" /></template>
        </VButton>
        <VButton v-if="!profile.archived && !state(profile.id).active" size="small" severity="secondary" outlined :disabled="busy || profile.found === false" :label="t('settings.claudeAccounts.signIn')" :data-testid="`${family}-profile-signin`" @click="signIn(profile.id)" />
        <VButton v-if="!profile.archived" v-tooltip="t('settings.claudeAccounts.edit')" class="vr-compact-icon profile-edit" size="small" severity="secondary" outlined :disabled="busy" :aria-label="t('settings.claudeAccounts.edit')" :data-testid="`${family}-profile-edit`" @click="editProfile(profile.id, profile.name)">
          <template #icon><Pencil :size="14" aria-hidden="true" /></template>
        </VButton>
      </div>
    </div>
    <VDialog :visible="!!edit" modal :header="t(edit?.id ? 'settings.claudeAccounts.edit' : 'settings.claudeAccounts.add')" @update:visible="visible => { if (!visible) edit = null; }">
      <VMessage v-if="error" severity="error">{{ t('settings.subscriptionAccounts.error') }}</VMessage>
      <form class="editor" @submit.prevent="save">
        <VInputText v-model="name" autofocus maxlength="60" :aria-label="t('settings.claudeAccounts.name')" :placeholder="t('settings.claudeAccounts.name')" :data-testid="`${family}-profile-name`" />
        <VButton type="submit" size="small" :label="t('settings.providers.save')" :disabled="busy || !name.trim()" :data-testid="`${family}-profile-save`" />
      </form>
      <div v-if="edit?.id" class="archive-action">
        <VButton type="button" size="small" severity="secondary" text :label="t('settings.subscriptionAccounts.archive')" :disabled="busy" data-testid="subscription-profile-archive" @click="archiveProfile(edit.id, true)">
          <template #icon><Archive :size="14" aria-hidden="true" /></template>
        </VButton>
        <span>{{ t('settings.subscriptionAccounts.archiveHint') }}</span>
      </div>
    </VDialog>
    <VDialog :visible="!!login" modal :header="t('settings.claudeAccounts.signIn')" @update:visible="visible => { if (!visible) login = null; }">
      <VMessage v-if="error" severity="error">{{ t('settings.subscriptionAccounts.error') }}</VMessage>
      <p>{{ t('settings.claudeAccounts.workspace') }}</p>
      <div class="editor">
        <VButton size="small" severity="secondary" outlined :label="t(copied ? 'settings.claudeAccounts.copied' : 'settings.claudeAccounts.copy')" :disabled="busy" :data-testid="`${family}-profile-copy`" @click="copy" />
        <VButton size="small" :label="t('settings.claudeAccounts.done')" :disabled="busy" :data-testid="`${family}-profile-done`" @click="finish" />
      </div>
    </VDialog>
  </div>
</template>

<style scoped>
.profiles { flex: 1 0 100%; display: grid; justify-items: start; gap: var(--vr-space-1); container-type: inline-size; min-width: 0; }
.profiles:empty { display: none; }
.profile { display: flex; align-items: center; gap: var(--vr-space-1) var(--provider-column-gap, var(--vr-space-2)); width: 100%; min-width: 0; }
.profile-picker { flex: 0 1 auto; min-width: 0; max-width: 58%; }
.name { flex: 0 0 var(--provider-label-width, 8.5rem); font-size: var(--vr-font-size-sm); font-weight: 600; overflow-wrap: anywhere; }
.status { padding: 1px var(--vr-space-2); white-space: nowrap; border-radius: var(--vr-radius-full); background: var(--vr-color-chip-bg); color: var(--vr-color-text-muted); font-size: var(--vr-font-size-2xs); }
.status[data-active='true'] { color: var(--vr-color-success); }
.identity { flex: 1 1 0; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; font-size: var(--vr-font-size-xs); }
.actions { display: flex; flex: none; gap: var(--vr-space-1); margin-inline-start: auto; }
.archive-action { display: flex; align-items: center; flex-wrap: wrap; gap: var(--vr-space-2); margin-top: var(--vr-space-3); font-size: var(--vr-font-size-xs); color: var(--vr-color-text-muted); }
.editor { display: flex; flex-wrap: wrap; gap: var(--vr-space-2); }
@container (max-width: 35rem) {
  .profile { flex-wrap: wrap; }
  .profile-picker { flex-basis: 100%; max-width: 100%; }
  .identity { flex: 0 1 auto; white-space: normal; overflow-wrap: anywhere; }
}
@media (pointer: coarse) {
  .actions .profile-edit { width: var(--vr-size-touch); min-width: var(--vr-size-touch); min-height: var(--vr-size-touch); }
}
</style>
