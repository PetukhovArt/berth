<script setup lang="ts">
import { computed, onMounted, onUnmounted, shallowRef, watch } from 'vue';
import { claudeProfileGatewayPath, claudeProfileLoginCommand, getClaudeProfileStatus, isClaudeProfile, refreshClaudeProfile, saveClaudeProfile, useProviders } from '../../../shared/api/providers';
import { useConnectors } from '../../../shared/api/connectors/api';
import { fsOpenExternal } from '../../../shared/api/fs';
import MultiFilterSelect from '../../../shared/ui/MultiFilterSelect.vue';
import { copyText } from '../../../shared/lib/atlassian';
import { t } from '../../../shared/lib/i18n/i18n';
import { VButton, VDialog, VInputText, VMessage, vTooltip } from '../../../shared/ui/kit';
import { ExternalLink, Pencil, Plus } from '../../../shared/ui/icons';

const providers = useProviders();
const profiles = computed(() => providers.value.filter((row) => isClaudeProfile(row.id)));
const edit = shallowRef<{ id: string | null } | null>(null);
const name = shallowRef('');
const gitHosts = shallowRef<string[]>([]);
const connectors = useConnectors();
const hostOptions = computed(() => {
  const hosts = new Set(gitHosts.value);
  for (const connector of connectors.connectors.value) {
    if (connector.kind !== 'github' && connector.kind !== 'gitlab') continue;
    try {
      const host = new URL(connector.base_url).hostname.toLowerCase().replace(/\.$/, '');
      if (host) hosts.add(host === 'api.github.com' && connector.kind === 'github' ? 'github.com' : host);
    } catch { continue; }
  }
  return [...hosts].sort().map((host) => ({ value: host, label: host }));
});
const canConfigureServer = computed(() => {
  const id = edit.value?.id;
  const status = id && getClaudeProfileStatus(id);
  return !!status && !status.signed_in;
});
const login = shallowRef<{ id: string; command: string } | null>(null);
const busy = shallowRef(false);
const copied = shallowRef(false);
const error = shallowRef<'generic' | 'openServerError' | null>(null);

function refresh() {
  void Promise.allSettled(profiles.value.map(({ id }) => refreshClaudeProfile(id)));
}

watch(profiles, refresh, { immediate: true });
onMounted(() => {
  window.addEventListener('focus', refresh);
});
onUnmounted(() => window.removeEventListener('focus', refresh));

async function task(run: () => Promise<void>, failure: 'generic' | 'openServerError' = 'generic') {
  if (busy.value) return;
  busy.value = true;
  error.value = null;
  try {
    await run();
  } catch {
    error.value = failure;
  } finally {
    busy.value = false;
  }
}

function startEdit(id: string | null, label = '') {
  name.value = label;
  gitHosts.value = [...(profiles.value.find((profile) => profile.id === id)?.git_hosts ?? [])];
  error.value = null;
  edit.value = { id };
  void connectors.list();
}

function save() {
  const current = edit.value;
  if (!current || !name.value.trim()) return;
  void task(async () => {
    const id = await saveClaudeProfile(current.id, name.value, gitHosts.value);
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

function openServerConfig() {
  const id = edit.value?.id;
  if (!id || !canConfigureServer.value) return;
  void task(async () => {
    const path = await claudeProfileGatewayPath(id);
    await fsOpenExternal(path);
    await refreshClaudeProfile(id);
  }, 'openServerError');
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
    <VMessage v-if="error && !edit" severity="error" size="small">{{ t(`settings.claudeAccounts.${error}`) }}</VMessage>
    <div v-for="profile in profiles" :key="profile.id" class="profile" data-testid="claude-profile-row">
      <b class="name">{{ profile.name }}</b>
      <div class="profile-main">
        <span class="status" :data-ready="profileStatus(profile.id).ready" data-testid="claude-profile-status">{{ profileStatus(profile.id).text }}</span>
        <span v-if="profileStatus(profile.id).detail" class="identity">{{ profileStatus(profile.id).detail }}</span>
        <span v-if="profile.git_hosts?.length" class="scope" data-testid="claude-profile-scope">{{ profile.git_hosts.join(', ') }}</span>
      </div>
      <div class="profile-actions">
        <VButton v-if="!getClaudeProfileStatus(profile.id)?.signed_in && !getClaudeProfileStatus(profile.id)?.gateway" size="small" severity="secondary" outlined :label="t('settings.claudeAccounts.signIn')" :disabled="busy" data-testid="claude-profile-signin" @click="signIn(profile.id)" />
        <VButton v-tooltip="t('settings.claudeAccounts.edit')" class="vr-compact-icon" size="small" severity="secondary" outlined :aria-label="t('settings.claudeAccounts.edit')" :disabled="busy" data-testid="claude-profile-edit" @click="startEdit(profile.id, profile.name)">
          <template #icon><Pencil :size="14" aria-hidden="true" /></template>
        </VButton>
      </div>
    </div>
    <VButton v-tooltip="t('settings.claudeAccounts.add')" class="vr-compact-icon" size="small" severity="secondary" outlined :aria-label="t('settings.claudeAccounts.add')" :disabled="busy" data-testid="claude-profile-add" @click="startEdit(null)">
      <template #icon><Plus :size="14" aria-hidden="true" /></template>
    </VButton>
    <VDialog :visible="!!edit" modal :header="t(edit?.id ? 'settings.claudeAccounts.edit' : 'settings.claudeAccounts.add')" @update:visible="visible => { if (!visible) edit = null; }">
      <form class="profile-editor" @submit.prevent="save">
        <label class="profile-field">
          <span>{{ t('settings.claudeAccounts.name') }}</span>
          <VInputText v-model="name" autofocus maxlength="60" data-testid="claude-profile-name" />
        </label>
        <label class="profile-field">
          <span>{{ t('settings.claudeAccounts.gitHosts') }}</span>
          <MultiFilterSelect v-model="gitHosts" :options="hostOptions" :filter="hostOptions.length > 6" :placeholder="t('settings.claudeAccounts.anyGitHost')" :aria-label="t('settings.claudeAccounts.gitHosts')" data-testid="claude-profile-git-hosts" />
          <span class="scope">{{ t('settings.claudeAccounts.gitHostsHint') }}</span>
        </label>
        <VMessage v-if="error" severity="error" size="small">{{ t(`settings.claudeAccounts.${error}`) }}</VMessage>
        <div class="profile-editor-actions">
          <VButton v-if="canConfigureServer" type="button" size="small" severity="secondary" outlined :label="t('settings.claudeAccounts.openServer')" :disabled="busy" data-testid="claude-profile-open-server" @click="openServerConfig">
            <template #icon><ExternalLink :size="14" aria-hidden="true" /></template>
          </VButton>
          <VButton type="submit" size="small" :label="t('settings.providers.save')" :disabled="busy || !name.trim()" data-testid="claude-profile-save" />
        </div>
      </form>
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
.profile-editor-actions { display: flex; flex-wrap: wrap; justify-content: flex-end; gap: var(--vr-space-2); }
.scope { min-width: 0; overflow-wrap: anywhere; color: var(--vr-color-text-muted); font-size: var(--vr-font-size-xs); }
.editor { display: flex; flex-wrap: wrap; gap: var(--vr-space-2); }
.instructions { display: grid; gap: var(--vr-space-2); }
</style>
