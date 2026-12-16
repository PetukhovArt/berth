<script setup lang="ts">
import { computed, onMounted, onUnmounted, shallowRef, watch } from 'vue';
import { claudeProfileGatewayPath, claudeProfileLoginCommand, getClaudeProfileStatus, isClaudeProfile, refreshClaudeProfile, saveClaudeProfile, useProviders } from '../../../shared/api/providers';
import { copyText } from '../../../shared/lib/atlassian';
import { t } from '../../../shared/lib/i18n/i18n';
import { VButton, VDialog, VInputText, VMessage, vTooltip } from '../../../shared/ui/kit';
import { Pencil } from '../../../shared/ui/icons';

const providers = useProviders();
const profiles = computed(() => providers.value.filter((row) => isClaudeProfile(row.id)));
const edit = shallowRef<{ id: string | null } | null>(null);
const name = shallowRef('');
const gitHosts = shallowRef('');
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
  gitHosts.value = profiles.value.find((profile) => profile.id === id)?.git_hosts?.join(', ') ?? '';
  edit.value = { id };
}

function save() {
  const current = edit.value;
  if (!current || !name.value.trim()) return;
  void task(async () => {
    const id = await saveClaudeProfile(current.id, name.value, gitHosts.value.split(/[,\s]+/).filter(Boolean));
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

function profileStatus(id: string) {
  const status = getClaudeProfileStatus(id);
  if (!status) return { text: t('connectors.ai.status.unchecked'), ready: false, detail: '' };
  if (status.gateway) return {
    text: t(status.gateway_configured ? 'settings.claudeAccounts.gatewayConfigured' : 'settings.claudeAccounts.gatewayIncomplete'),
    ready: status.gateway_configured,
    detail: t('settings.claudeAccounts.gatewayIdentity'),
  };
  return {
    text: t(status.signed_in ? 'settings.claudeAccounts.signedIn' : 'settings.claudeAccounts.signedOut'),
    ready: status.signed_in,
    detail: status.email ?? '',
  };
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
      <b class="name">{{ profile.name }}</b>
      <div class="profile-main">
        <span class="status" :data-ready="profileStatus(profile.id).ready" data-testid="claude-profile-status">{{ profileStatus(profile.id).text }}</span>
        <span v-if="profileStatus(profile.id).detail" class="identity">{{ profileStatus(profile.id).detail }}</span>
        <span v-if="profile.git_hosts?.length" class="scope" data-testid="claude-profile-scope">{{ profile.git_hosts.join(', ') }}</span>
      </div>
      <div class="profile-actions">
        <VButton v-if="!getClaudeProfileStatus(profile.id)?.signed_in && !getClaudeProfileStatus(profile.id)?.gateway" size="small" severity="secondary" outlined :label="t('settings.claudeAccounts.signIn')" :disabled="busy" data-testid="claude-profile-signin" @click="signIn(profile.id)" />
        <VButton v-if="!getClaudeProfileStatus(profile.id)?.signed_in" size="small" severity="secondary" outlined :label="t('settings.claudeAccounts.gateway')" :disabled="busy" data-testid="claude-profile-gateway" @click="configureGateway(profile.id)" />
        <VButton v-tooltip="t('settings.claudeAccounts.edit')" class="vr-compact-icon" size="small" severity="secondary" outlined :aria-label="t('settings.claudeAccounts.edit')" :disabled="busy" data-testid="claude-profile-edit" @click="startEdit(profile.id, profile.name)">
          <template #icon><Pencil :size="14" aria-hidden="true" /></template>
        </VButton>
      </div>
    </div>
    <VButton size="small" severity="secondary" outlined :label="t('settings.claudeAccounts.add')" :disabled="busy" data-testid="claude-profile-add" @click="startEdit(null)" />
    <VDialog :visible="!!edit" modal :header="t(edit?.id ? 'settings.claudeAccounts.edit' : 'settings.claudeAccounts.add')" @update:visible="visible => { if (!visible) edit = null; }">
      <form class="profile-editor" @submit.prevent="save">
        <label class="profile-field">
          <span>{{ t('settings.claudeAccounts.name') }}</span>
          <VInputText v-model="name" autofocus maxlength="60" data-testid="claude-profile-name" />
        </label>
        <label class="profile-field">
          <span>{{ t('settings.claudeAccounts.gitHosts') }}</span>
          <VInputText v-model="gitHosts" placeholder="git.example.com" data-testid="claude-profile-git-hosts" />
          <span class="scope">{{ t('settings.claudeAccounts.gitHostsHint') }}</span>
        </label>
        <VMessage v-if="error" severity="error" size="small">{{ t('settings.claudeAccounts.invalidProfileFields') }}</VMessage>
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
.profile { display: flex; flex-wrap: wrap; align-items: center; gap: var(--vr-space-1) var(--provider-column-gap, var(--vr-space-2)); width: 100%; min-width: 0; }
.profile-main { display: flex; flex: 1 1 12rem; flex-wrap: wrap; align-items: center; gap: var(--vr-space-1) var(--vr-space-2); min-width: 0; }
.name { flex: 0 0 var(--provider-label-width, 8.5rem); max-width: 100%; overflow-wrap: anywhere; font-size: var(--vr-font-size-sm); font-weight: 600; }
.status { padding: 1px var(--vr-space-2); white-space: nowrap; border-radius: var(--vr-radius-full); background: var(--vr-color-chip-bg); color: var(--vr-color-text-muted); font-size: var(--vr-font-size-2xs); }
.status[data-ready='true'] { color: var(--vr-color-success); }
.identity { min-width: 0; overflow-wrap: anywhere; font-size: var(--vr-font-size-xs); }
.profile-actions { display: flex; flex-wrap: wrap; gap: var(--vr-space-1); margin-inline-start: auto; }
.profile-editor, .profile-field { display: grid; gap: var(--vr-space-2); }
.profile-editor > :last-child { justify-self: end; }
.scope { min-width: 0; overflow-wrap: anywhere; color: var(--vr-color-text-muted); font-size: var(--vr-font-size-xs); }
.editor { display: flex; flex-wrap: wrap; gap: var(--vr-space-2); }
.instructions { display: grid; gap: var(--vr-space-2); }
</style>
