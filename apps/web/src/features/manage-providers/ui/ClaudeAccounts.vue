<script setup lang="ts">
import { computed, onMounted, onUnmounted, shallowRef, watch } from 'vue';
import { claudeProfileGatewayPath, claudeProfileLoginCommand, getClaudeProfileStatus, isClaudeProfile, refreshClaudeProfile, saveClaudeProfile, useProviders } from '../../../shared/api/providers';
import { copyText } from '../../../shared/lib/atlassian';
import { t } from '../../../shared/lib/i18n/i18n';
import { VButton, VDialog, VInputText, VMessage } from '../../../shared/ui/kit';

const providers = useProviders();
const profiles = computed(() => providers.value.filter((row) => isClaudeProfile(row.id)));
const edit = shallowRef<{ id: string | null } | null>(null);
const name = shallowRef('');
const login = shallowRef<{ id: string; command: string } | null>(null);
const gateway = shallowRef<{ id: string; path: string } | null>(null);
const busy = shallowRef(false);
const copied = shallowRef(false);
const error = shallowRef(false);

function refresh() {
  void Promise.allSettled(profiles.value.map(({ id }) => refreshClaudeProfile(id)));
}

watch(profiles, refresh, { immediate: true });
onMounted(() => {
  window.addEventListener('focus', refresh);
});
onUnmounted(() => window.removeEventListener('focus', refresh));

async function task(run: () => Promise<void>) {
  if (busy.value) return;
  busy.value = true;
  error.value = false;
  try {
    await run();
  } catch {
    error.value = true;
  } finally {
    busy.value = false;
  }
}

function startEdit(id: string | null, label = '') {
  name.value = label;
  edit.value = { id };
}

function save() {
  const current = edit.value;
  if (!current || !name.value.trim()) return;
  void task(async () => {
    const id = await saveClaudeProfile(current.id, name.value);
    edit.value = null;
    await refreshClaudeProfile(id);
  });
}

function signIn(id: string) {
  void task(async () => {
    copied.value = false;
    login.value = { id, command: await claudeProfileLoginCommand(id) };
  });
}

function configureGateway(id: string) {
  void task(async () => {
    copied.value = false;
    gateway.value = { id, path: await claudeProfileGatewayPath(id) };
    await refreshClaudeProfile(id);
  });
}

function copyGatewayPath() {
  const path = gateway.value?.path;
  if (path) void task(async () => {
    await copyText(path);
    copied.value = true;
  });
}

function finishGateway() {
  const id = gateway.value?.id;
  if (!id) return;
  void task(async () => {
    await refreshClaudeProfile(id);
    if (getClaudeProfileStatus(id)?.gateway_configured) gateway.value = null;
  });
}

function profileStatus(id: string): string {
  const status = getClaudeProfileStatus(id);
  if (status?.gateway) return t(status.gateway_configured ? 'settings.claudeAccounts.gatewayConfigured' : 'settings.claudeAccounts.gatewayIncomplete');
  return status?.email || t(status?.signed_in ? 'settings.claudeAccounts.signedIn' : 'settings.claudeAccounts.signedOut');
}

function copy() {
  const command = login.value?.command;
  if (command) void task(async () => {
    await copyText(command);
    copied.value = true;
  });
}

function finishLogin() {
  const id = login.value?.id;
  if (!id) return;
  void task(async () => {
    await refreshClaudeProfile(id);
    if (getClaudeProfileStatus(id)?.signed_in) login.value = null;
  });
}
</script>

<template>
  <div class="profiles" data-testid="claude-profiles">
    <VMessage v-if="error" severity="error" size="small">{{ t('settings.claudeAccounts.generic') }}</VMessage>
    <div v-for="profile in profiles" :key="profile.id" class="profile" data-testid="claude-profile-row">
      <span class="name">{{ profile.name }}</span>
      <span class="status">{{ profileStatus(profile.id) }}</span>
      <VButton size="small" text :label="t('settings.claudeAccounts.rename')" :disabled="busy" @click="startEdit(profile.id, profile.name)" />
      <VButton v-if="!getClaudeProfileStatus(profile.id)?.signed_in && !getClaudeProfileStatus(profile.id)?.gateway" size="small" outlined :label="t('settings.claudeAccounts.signIn')" :disabled="busy" data-testid="claude-profile-signin" @click="signIn(profile.id)" />
      <VButton v-if="!getClaudeProfileStatus(profile.id)?.signed_in" size="small" text :label="t('settings.claudeAccounts.gateway')" :disabled="busy" data-testid="claude-profile-gateway" @click="configureGateway(profile.id)" />
    </div>
    <VButton size="small" text :label="t('settings.claudeAccounts.add')" :disabled="busy" data-testid="claude-profile-add" @click="startEdit(null)" />
    <VDialog :visible="!!edit" modal :header="t(edit?.id ? 'settings.claudeAccounts.rename' : 'settings.claudeAccounts.add')" @update:visible="visible => { if (!visible) edit = null; }">
      <form class="editor" @submit.prevent="save">
        <VInputText v-model="name" autofocus maxlength="60" :aria-label="t('settings.claudeAccounts.name')" :placeholder="t('settings.claudeAccounts.name')" data-testid="claude-profile-name" />
        <VButton type="submit" size="small" :label="t('settings.providers.save')" :disabled="busy || !name.trim()" data-testid="claude-profile-save" />
      </form>
    </VDialog>
    <VDialog :visible="!!gateway" modal :header="t('settings.claudeAccounts.gateway')" @update:visible="visible => { if (!visible) gateway = null; }">
      <div class="instructions">
        <p>{{ t('settings.claudeAccounts.gatewayHelp') }}</p>
        <div class="editor">
          <VButton size="small" outlined :label="t(copied ? 'settings.claudeAccounts.copied' : 'settings.claudeAccounts.copyPath')" :disabled="busy" data-testid="claude-gateway-copy" @click="copyGatewayPath" />
          <VButton size="small" :label="t('settings.claudeAccounts.done')" :disabled="busy" data-testid="claude-gateway-done" @click="finishGateway" />
        </div>
      </div>
    </VDialog>
    <VDialog :visible="!!login" modal :header="t('settings.claudeAccounts.signIn')" @update:visible="visible => { if (!visible) login = null; }">
      <div class="instructions">
        <p>{{ t('settings.claudeAccounts.workspace') }}</p>
        <div class="editor">
          <VButton size="small" outlined :label="t(copied ? 'settings.claudeAccounts.copied' : 'settings.claudeAccounts.copy')" :disabled="busy" data-testid="claude-profile-copy" @click="copy" />
          <VButton size="small" :label="t('settings.claudeAccounts.done')" :disabled="busy" data-testid="claude-profile-done" @click="finishLogin" />
        </div>
      </div>
    </VDialog>
  </div>
</template>

<style scoped>
.profiles { flex: 1 0 100%; display: grid; justify-items: start; gap: var(--vr-space-1); }
.profile { display: flex; flex-wrap: wrap; align-items: center; gap: var(--vr-space-2); width: 100%; }
.name { min-width: 7rem; }
.status { flex: 1; color: var(--vr-color-text-muted); font-size: var(--vr-font-size-xs); }
.editor { display: flex; flex-wrap: wrap; gap: var(--vr-space-2); }
.instructions { display: grid; gap: var(--vr-space-2); }
</style>
