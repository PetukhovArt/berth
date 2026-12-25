<script setup lang="ts">
import ProfileDefaults from './ProfileDefaults.vue';
import { computed, onMounted, onUnmounted, shallowRef, watch } from 'vue';
import { claudeProfileGatewayPath, claudeProfileLoginCommand, getClaudeProfileStatus, isClaudeProfile, refreshClaudeProfile, saveClaudeProfile, setSubscriptionProfileArchived, useProviders, type ClaudeScopeChange, type ProfileQuotaConfig } from '../../../shared/api/providers';
import { useConnectors } from '../../../shared/api/connectors/api';
import { fsOpenExternal } from '../../../shared/api/fs';
import ClaudeProjectScopePicker from './ClaudeProjectScopePicker.vue';
import type { ClaudeScopeDraft } from '../model/claudeProjectTree';
import { parseGitProjectScope } from '../../../shared/api/claudeProjectScopes';
import { copyText } from '../../../shared/lib/atlassian';
import { emptyQuotaConfig, normalizeQuotaOrigin } from '../../../entities/subscription-limits';
import { t } from '../../../shared/lib/i18n/i18n';
import { VButton, VDialog, VInputText, VMessage, VSelect, vTooltip } from '../../../shared/ui/kit';
import { Archive, ArchiveRestore, ExternalLink, Pencil } from '../../../shared/ui/icons';

const providers = useProviders();
const profiles = computed(() => providers.value.filter((row) => isClaudeProfile(row.id)));
const edit = shallowRef<{ id: string | null } | null>(null);
const name = shallowRef('');
const originalScopes = shallowRef<string[] | null>(null);
const scopeDraft = shallowRef<ClaudeScopeDraft>({ all: false, confirmedAll: false, rules: [] });
const manualScope = shallowRef('');
const connectors = useConnectors();
const scopeChange = computed<ClaudeScopeChange | null>(() => {
  if (!edit.value) return null;
  const draft = scopeDraft.value;
  if (draft.all) {
    if (!draft.confirmedAll) return null;
    return edit.value.id && originalScopes.value === null ? { gitHosts: null } : { gitHosts: [], allowUnrestricted: true };
  }
  if (manualScope.value.trim()) return null;
  if (edit.value.id && JSON.stringify(draft.rules) === JSON.stringify(originalScopes.value)) return { gitHosts: null };
  if (!draft.rules.length) return null;
  return draft.rules.every(parseGitProjectScope) ? { gitHosts: draft.rules } : null;
});
function profileScopeLabel(scopes: string[] | null | undefined): string {
  if (scopes == null) return t('settings.claudeAccounts.allProjects');
  if (!scopes.length) return t('settings.claudeAccounts.noAllowedProjects');
  if (!scopes.every(parseGitProjectScope)) return t('settings.claudeAccounts.invalidProfileScope');
  return scopes.length === 1 ? scopes[0] ?? '' : t('settings.claudeAccounts.scopeCount', { count: scopes.length });
}
const canConfigureServer = computed(() => {
  const id = edit.value?.id;
  const status = id && getClaudeProfileStatus(id);
  return !!status && !status.signed_in;
});
const quotaSource = shallowRef<ProfileQuotaConfig['source']>('none');
const quotaUrl = shallowRef('');
const dailyBudget = shallowRef('');
const canConfigureLimits = computed(() => !!edit.value?.id && !!getClaudeProfileStatus(edit.value.id)?.gateway);
const quotaSourceOptions = computed(() => [
  { label: t('chat.subscriptionLimits.disabled'), value: 'none' },
  { label: 'OmniStat', value: 'omnistat' },
]);
const quotaValid = computed(() => !canConfigureLimits.value || quotaSource.value !== 'omnistat'
  || (!!normalizeQuotaOrigin(quotaUrl.value) && (!dailyBudget.value.trim() || (Number.isFinite(Number(dailyBudget.value)) && Number(dailyBudget.value) > 0))));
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
  const quota = profiles.value.find((profile) => profile.id === id)?.limits ?? emptyQuotaConfig;
  quotaSource.value = quota.source;
  quotaUrl.value = quota.url;
  dailyBudget.value = quota.dailyLimitUsd?.toString() ?? '';
  const scopes = profiles.value.find((profile) => profile.id === id)?.git_hosts ?? null;
  originalScopes.value = scopes === null ? null : [...scopes];
  const all = id !== null && scopes === null;
  scopeDraft.value = { all, confirmedAll: all, rules: [...(scopes ?? [])] };
  manualScope.value = '';
  error.value = null;
  edit.value = { id };
  void connectors.list();
}

defineExpose({ addProfile: () => startEdit(null), busy });

function save() {
  const current = edit.value;
  const scope = scopeChange.value;
  if (!current || !scope || !quotaValid.value || !name.value.trim()) return;
  void task(async () => {
    const limits = canConfigureLimits.value ? {
      source: quotaSource.value,
      url: normalizeQuotaOrigin(quotaUrl.value) ?? '',
      dailyLimitUsd: dailyBudget.value.trim() ? Number(dailyBudget.value) : undefined,
    } : undefined;
    const id = await saveClaudeProfile(current.id, name.value, scope, limits);
    edit.value = null;
    await refreshClaudeProfile(id);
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
    <VMessage v-if="error && !edit" severity="error">{{ t(`settings.claudeAccounts.${error}`) }}</VMessage>
    <div v-for="profile in profiles" :key="profile.id" class="profile" :data-profile-id="profile.id" data-testid="claude-profile-row">
      <b v-if="profile.archived" class="name">{{ profile.name }}</b>
      <ProfileDefaults v-else :id="profile.id" :label="profile.name" class="profile-picker" />
      <div class="profile-main">
        <span class="status" :data-ready="!profile.archived && profileStatus(profile.id).ready" data-testid="claude-profile-status">{{ profile.archived ? t('settings.subscriptionAccounts.archived') : profileStatus(profile.id).text }}</span>
        <span v-if="!profile.archived && profileStatus(profile.id).detail" class="identity" v-tooltip="profileStatus(profile.id).detail">{{ profileStatus(profile.id).detail }}</span>
        <span class="scope" v-tooltip="profile.git_hosts?.join(', ') ?? ''" data-testid="claude-profile-scope">{{ profileScopeLabel(profile.git_hosts) }}</span>
      </div>
      <div class="profile-actions">
        <VButton v-if="profile.archived" class="profile-restore" size="small" severity="secondary" outlined :label="t('settings.subscriptionAccounts.restore')" :disabled="busy" data-testid="claude-profile-restore" @click="archiveProfile(profile.id, false)">
          <template #icon><ArchiveRestore :size="14" aria-hidden="true" /></template>
        </VButton>
        <VButton v-if="!profile.archived && !getClaudeProfileStatus(profile.id)?.signed_in && !getClaudeProfileStatus(profile.id)?.gateway" size="small" severity="secondary" outlined :label="t('settings.claudeAccounts.signIn')" :disabled="busy" data-testid="claude-profile-signin" @click="signIn(profile.id)" />
        <VButton v-if="!profile.archived" v-tooltip="t('settings.claudeAccounts.edit')" class="vr-compact-icon profile-edit" size="small" severity="secondary" outlined :aria-label="t('settings.claudeAccounts.edit')" :disabled="busy" data-testid="claude-profile-edit" @click="startEdit(profile.id, profile.name)">
          <template #icon><Pencil :size="14" aria-hidden="true" /></template>
        </VButton>
      </div>
    </div>
    <VDialog :visible="!!edit" modal class="claude-profile-dialog" :style="{ width: 'min(38rem, calc(100vw - 24px))' }" :header="t(edit?.id ? 'settings.claudeAccounts.edit' : 'settings.claudeAccounts.add')" @update:visible="visible => { if (!visible) edit = null; }">
      <form id="claude-profile-editor" class="profile-editor" @submit.prevent="save">
        <label class="profile-field">
          <span>{{ t('settings.claudeAccounts.name') }}</span>
          <VInputText v-model="name" autofocus maxlength="60" data-testid="claude-profile-name" />
        </label>
        <section class="profile-field" :aria-label="t('settings.claudeAccounts.allowedProjects')">
          <span>{{ t('settings.claudeAccounts.allowedProjects') }}</span>
          <ClaudeProjectScopePicker v-if="edit" v-model="scopeDraft" v-model:manual="manualScope" :busy="busy" />
        </section>
        <details v-if="canConfigureLimits" class="profile-field quota-editor" data-testid="quota-settings">
          <summary>{{ t('chat.subscriptionLimits.title') }}</summary>
          <div class="profile-field">
            <label id="quota-source-label">{{ t('chat.subscriptionLimits.source') }}</label>
            <VSelect v-model="quotaSource" :options="quotaSourceOptions" option-label="label" option-value="value" aria-labelledby="quota-source-label" data-testid="quota-source" />
            <template v-if="quotaSource === 'omnistat'">
              <label for="quota-origin">{{ t('chat.subscriptionLimits.endpoint') }}</label>
              <VInputText id="quota-origin" v-model="quotaUrl" placeholder="http://server:88" type="url" required data-testid="quota-url" />
              <label for="quota-budget">{{ t('chat.subscriptionLimits.dailyBudget') }}</label>
              <VInputText id="quota-budget" v-model="dailyBudget" type="number" min="0.01" step="0.01" data-testid="quota-budget" />
              <span class="scope">{{ t('chat.subscriptionLimits.quotaHint') }}</span>
            </template>
          </div>
        </details>
      </form>
      <template #footer>
        <div class="profile-editor-footer">
          <VMessage v-if="error" severity="error">{{ t(`settings.claudeAccounts.${error}`) }}</VMessage>
          <div v-if="edit?.id" class="profile-archive">
            <VButton type="button" size="small" severity="secondary" text :label="t('settings.subscriptionAccounts.archive')" :disabled="busy" data-testid="claude-profile-archive" @click="archiveProfile(edit.id, true)">
              <template #icon><Archive :size="14" aria-hidden="true" /></template>
            </VButton>
            <span class="scope">{{ t('settings.subscriptionAccounts.archiveHint') }}</span>
          </div>
          <div class="profile-editor-actions">
            <VButton v-if="canConfigureServer" type="button" size="small" severity="secondary" outlined :label="t('settings.claudeAccounts.openServer')" :disabled="busy" data-testid="claude-profile-open-server" @click="openServerConfig">
              <template #icon><ExternalLink :size="14" aria-hidden="true" /></template>
            </VButton>
            <VButton type="submit" form="claude-profile-editor" size="small" :label="t('settings.providers.save')" :disabled="busy || !scopeChange || !quotaValid || !name.trim()" data-testid="claude-profile-save" />
          </div>
        </div>
      </template>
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
.profiles { flex: 1 0 100%; display: grid; justify-items: start; gap: var(--vr-space-1); container-type: inline-size; min-width: 0; }
.profiles:empty { display: none; }
.profile { display: flex; align-items: center; gap: var(--vr-space-1) var(--provider-column-gap, var(--vr-space-2)); width: 100%; min-width: 0; }
.profile-main { display: flex; flex: 1 1 0; align-items: center; gap: var(--vr-space-1) var(--vr-space-2); min-width: 0; }
.profile-picker { flex: 0 1 auto; min-width: 0; max-width: 58%; }
.name { flex: 0 0 var(--provider-label-width, 8.5rem); max-width: 100%; overflow-wrap: anywhere; font-size: var(--vr-font-size-sm); font-weight: 600; }
.status { padding: 1px var(--vr-space-2); white-space: nowrap; border-radius: var(--vr-radius-full); background: var(--vr-color-chip-bg); color: var(--vr-color-text-muted); font-size: var(--vr-font-size-2xs); }
.status[data-ready='true'] { color: var(--vr-color-success); }
.identity { min-width: 0; overflow-wrap: anywhere; font-size: var(--vr-font-size-xs); }
.profile-main :is(.identity, .scope) { flex: 1 1 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.profile-actions { display: flex; flex: none; flex-wrap: wrap; gap: var(--vr-space-1); margin-inline-start: auto; }
.profile-editor, .profile-field, .profile-editor-footer { display: grid; gap: var(--vr-space-2); }
.profile-editor :deep(.scope-tree) { max-block-size: none; overflow: visible; }
.profile-editor-footer { width: 100%; }
.profile-archive { display: flex; flex-wrap: wrap; align-items: center; gap: var(--vr-space-2); }
.quota-editor summary { cursor: pointer; margin-block: var(--vr-space-2); }
.profile-editor-actions { display: flex; flex-wrap: wrap; justify-content: flex-end; gap: var(--vr-space-2); }
.scope { min-width: 0; overflow-wrap: anywhere; color: var(--vr-color-text-muted); font-size: var(--vr-font-size-xs); }
.editor { display: flex; flex-wrap: wrap; gap: var(--vr-space-2); }
.instructions { display: grid; gap: var(--vr-space-2); }
@media (pointer: coarse) {
  :global(.claude-profile-dialog) {
    --vr-size-control: var(--vr-size-touch);
    --vr-row-min: var(--vr-size-touch);
    --vr-size-row-touch: var(--vr-size-touch);
  }
}
@container (max-width: 35rem) {
  .profile { flex-wrap: wrap; }
  .profile-picker { flex-basis: 100%; max-width: 100%; }
  .profile-main { flex: 1 1 auto; flex-wrap: wrap; }
  .profile-main :is(.identity, .scope) { flex: 0 1 auto; white-space: normal; overflow-wrap: anywhere; }
}
@media (pointer: coarse) {
  .profile-actions .profile-restore { min-width: var(--vr-size-touch); min-height: var(--vr-size-touch); }
  .profile-actions .profile-edit { width: var(--vr-size-touch); min-width: var(--vr-size-touch); min-height: var(--vr-size-touch); }
}
</style>
