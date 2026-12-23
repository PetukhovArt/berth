<script setup lang="ts">
import { computed, onMounted, shallowRef, useTemplateRef } from 'vue';
import { VButton, VInputText, VMessage, VSelect, vTooltip, VIconButton } from '../../../shared/ui/kit';
import { Pencil, Plus } from '../../../shared/ui/icons';
import HarnessIcon from '../../../shared/ui/HarnessIcon.vue';
import { agentKindDefaults } from '../../../entities/session';
import { isDefaultAgentKind, SETTINGS } from '../../../shared/config/settings/schema';
import { useSettings } from '../../../shared/config/settings/store';
import AgentKindDefaults from './AgentKindDefaults.vue';
import AiAccounts from './AiAccounts.vue';
import ClaudeAccounts from './ClaudeAccounts.vue';
import SubscriptionAccounts from './SubscriptionAccounts.vue';
import { isDesktop } from '../../../bridge';
import { useAiAccounts, type AiKind } from '../../../shared/api/connectors/ai';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { SUBSCRIPTION_FAMILIES, isNamedProfile, isOfferedProvider, profileFamily, reloadProviders, removeAcpProvider, saveAcpProvider, useProviders, type Provider, type SubscriptionFamily } from '../../../shared/api/providers';

const { t } = useI18n();
const { values, setMany } = useSettings();
const kindOptions = computed(() => SETTINGS['sessions.default_kind'].options.map((option) => ({ value: option.value, label: t(option.label) })));

function pickDefaultKind(next: unknown) {
  const settings = values.value;
  const previous = settings['sessions.default_kind'];
  if (typeof next !== 'string' || !isDefaultAgentKind(next) || next === previous) return;
  const defaults = { ...settings['sessions.agent_kind_defaults'] };
  if (isDefaultAgentKind(previous) && !defaults[previous] && (settings['sessions.default_model'].trim() || settings['sessions.default_effort'].trim())) {
    defaults[previous] = agentKindDefaults(settings, previous);
  }
  setMany({
    'sessions.default_kind': next,
    'sessions.agent_kind_defaults': defaults,
    'sessions.default_model': '',
    'sessions.default_effort': '',
  });
}

const providers = useProviders();
const claudeAccounts = useTemplateRef<InstanceType<typeof ClaudeAccounts>[]>('claudeAccounts');
const subscriptionAccounts = useTemplateRef<InstanceType<typeof SubscriptionAccounts>[]>('subscriptionAccounts');
function subscriptionFamily(groupId: string): SubscriptionFamily | null {
  const id = groupId === 'grok_build' ? 'grok' : groupId;
  return SUBSCRIPTION_FAMILIES.find((family) => family === id) ?? null;
}
const familyOf = (groupId: string) => groupId === 'claude' ? 'claude' : subscriptionFamily(groupId);
const profileControl = (groupId: string) => groupId === 'claude'
  ? claudeAccounts.value?.[0]
  : subscriptionAccounts.value?.find((account) => account.family === subscriptionFamily(groupId));
const hasProfiles = (id: string) => {
  const family = familyOf(id);
  return isDesktop && !!family && providers.value.some(({ id }) => profileFamily(id) === family);
};
const error = shallowRef<string | null>(null);
const ai = useAiAccounts();
const { accounts } = ai;
const CLI_NAMES: Readonly<Record<string, AiKind | undefined>> = { claude: 'claude', codex: 'codex', antigravity: 'antigravity', grok: 'grok_build' };
const groups = computed(() => {
  const groups = new Map<string, { id: string; name: string; kinds: AiKind[]; custom: Provider | null }>();
  for (const provider of providers.value.filter((provider) => isOfferedProvider(provider) && !isNamedProfile(provider.id))) {
    const kind = CLI_NAMES[provider.id];
    const id = kind ?? provider.id;
    const group = groups.get(id) ?? { id, name: provider.name, kinds: kind ? [kind] : [], custom: null };
    if (provider.acp && !provider.built_in) group.custom = provider;
    groups.set(id, group);
  }
  for (const account of accounts.value) {
    if (account.method === 'cli' && Object.values(CLI_NAMES).includes(account.kind) && !groups.has(account.kind)) groups.set(account.kind, { id: account.kind, name: account.label, kinds: [account.kind], custom: null });
  }
  return [...groups.values()].map((group) => {
    const id = group.id === 'grok_build' ? 'grok' : group.id;
    return {
      ...group,
      name: accounts.value.find((account) => group.kinds.includes(account.kind))?.label ?? group.name,
      agentKind: isDefaultAgentKind(id) ? id : null,
    };
  });
});
onMounted(() => {
  void reloadProviders();
  void ai.refresh();
});

const NEW = '';
const editing = shallowRef<string | null>(null);
const draftId = shallowRef('');
const draftName = shallowRef('');
const draftCommand = shallowRef('');
const draftArgs = shallowRef('');

async function run(task: () => Promise<void>): Promise<boolean> {
  try {
    await task();
    error.value = null;
    return true;
  } catch (e) {
    error.value = e instanceof Error ? e.message : String(e);
    return false;
  }
}

function startEdit(provider: Provider | null) {
  editing.value = provider?.id ?? NEW;
  draftId.value = provider?.id ?? '';
  draftName.value = provider && !provider.built_in ? provider.name : '';
  draftCommand.value = provider?.program ?? '';
  draftArgs.value = (provider?.args ?? []).join(' ');
}

async function saveEdit() {
  const saved = await run(() =>
    saveAcpProvider({ id: draftId.value.trim(), name: draftName.value.trim(), command: draftCommand.value.trim(), args: draftArgs.value.split(/\s+/).filter(Boolean) }),
  );
  if (saved) editing.value = null;
}

async function remove(provider: Provider) {
  const removed = await run(() => removeAcpProvider(provider.id));
  if (removed) editing.value = null;
}
</script>

<template>
  <div class="providers" data-testid="providers-panel">
    <VMessage v-if="error" severity="error" data-testid="providers-error">{{ error }}</VMessage>
    <p class="hint">{{ t('settings.providers.description') }}</p>
    <div class="vr-form-field default-kind">
      <label for="settings-default-agent-kind">{{ t('settings.def.sessionsDefaultKind.label') }}</label>
      <VSelect
        :model-value="values['sessions.default_kind']"
        :options="kindOptions"
        option-label="label"
        option-value="value"
        input-id="settings-default-agent-kind"
        data-testid="settings-default-agent-kind"
        @update:model-value="pickDefaultKind"
      />
    </div>
    <section v-for="group in groups" :key="group.id" class="agent-card" :class="{ 'multi-accounts': hasProfiles(group.id) }" :data-testid="`agent-settings-${group.id}`">
      <div class="agent-head">
        <h2 class="title">
          <HarnessIcon v-if="group.kinds.length" :harness="group.kinds[0] ?? group.id" :size="16" aria-hidden="true" />
          <span>{{ group.name }}</span>
        </h2>
        <VIconButton
          v-if="isDesktop && familyOf(group.id)"
          class="profile-add"
          :label="t('settings.claudeAccounts.add')"
          :disabled="profileControl(group.id)?.busy"
          :data-testid="`${familyOf(group.id)}-profile-add`"
          @click="profileControl(group.id)?.addProfile()"
        >
          <template #icon><Plus :size="12" aria-hidden="true" /></template>
        </VIconButton>
      </div>
      <AiAccounts v-if="group.kinds.length" class="agent-account" :kinds="group.kinds" :inline-label="hasProfiles(group.id) ? t('settings.claudeAccounts.personal') : undefined" inline />
      <ClaudeAccounts v-if="group.id === 'claude' && isDesktop" ref="claudeAccounts" />
      <template v-if="isDesktop">
        <SubscriptionAccounts v-for="family in SUBSCRIPTION_FAMILIES.filter((family) => family === subscriptionFamily(group.id))" :key="family" :family="family" ref="subscriptionAccounts" />
      </template>
      <AgentKindDefaults v-if="group.agentKind" :kind="group.agentKind" class="kind-defaults" />
      <VButton v-if="group.custom && editing !== group.custom.id" v-tooltip="t('settings.providers.edit')" :aria-label="t('settings.providers.edit')" class="custom-edit vr-compact-icon" size="small" severity="secondary" outlined :data-testid="`provider-edit-${group.custom.id}`" @click="startEdit(group.custom)">
        <template #icon><Pencil :size="14" aria-hidden="true" /></template>
      </VButton>
      <form v-if="group.custom && editing === group.custom.id" class="editor" :data-testid="`provider-editor-${group.custom.id}`" @submit.prevent="saveEdit">
        <label class="vr-form-field"><span>{{ t('settings.providers.name') }}</span><VInputText v-model="draftName" data-testid="provider-draft-name" /></label>
        <label class="vr-form-field"><span>{{ t('settings.providers.command') }}</span><VInputText v-model="draftCommand" data-testid="provider-draft-command" /></label>
        <label class="vr-form-field"><span>{{ t('settings.providers.args') }}</span><VInputText v-model="draftArgs" data-testid="provider-draft-args" /></label>
        <p class="hint">{{ t('settings.providers.argsHint') }}</p>
        <div class="row-actions">
          <VButton type="submit" :label="t('settings.providers.save')" size="small" :disabled="!draftCommand.trim()" data-testid="provider-draft-save" />
          <VButton :label="t('settings.providers.remove')" size="small" severity="secondary" outlined :data-testid="`provider-remove-${group.custom.id}`" @click="remove(group.custom)" />
          <VButton :label="t('settings.providers.cancel')" size="small" text data-testid="provider-draft-cancel" @click="editing = null" />
        </div>
      </form>
    </section>
    <section>
        <form v-if="editing === NEW" class="editor" data-testid="provider-editor-new" @submit.prevent="saveEdit">
          <label class="vr-form-field"><span>{{ t('settings.providers.id') }}</span><VInputText v-model="draftId" data-testid="provider-draft-id" /></label>
          <label class="vr-form-field"><span>{{ t('settings.providers.name') }}</span><VInputText v-model="draftName" data-testid="provider-draft-name" /></label>
          <label class="vr-form-field"><span>{{ t('settings.providers.command') }}</span><VInputText v-model="draftCommand" data-testid="provider-draft-command" /></label>
          <label class="vr-form-field"><span>{{ t('settings.providers.args') }}</span><VInputText v-model="draftArgs" data-testid="provider-draft-args" /></label>
          <p class="hint">{{ t('settings.providers.argsHint') }} {{ t('settings.providers.secretsHint') }}</p>
          <div class="row-actions">
            <VButton type="submit" :label="t('settings.providers.save')" size="small" :disabled="!draftId.trim() || !draftCommand.trim()" data-testid="provider-draft-save" />
            <VButton :label="t('settings.providers.cancel')" size="small" text data-testid="provider-draft-cancel" @click="editing = null" />
          </div>
        </form>
        <div v-else class="row-actions provider-footer">
          <VButton v-tooltip="t('settings.providers.add')" class="vr-compact-icon" size="small" severity="secondary" outlined :aria-label="t('settings.providers.add')" data-testid="provider-add" @click="startEdit(null)">
            <template #icon><Plus :size="14" aria-hidden="true" /></template>
          </VButton>
        </div>
    </section>
  </div>
</template>

<style scoped>
.providers {
  --provider-label-width: 8.5rem;
  --provider-column-gap: var(--vr-space-3);
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
}

.agent-card {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-1) var(--provider-column-gap);
  min-width: 0;
  padding: var(--vr-space-1) var(--vr-space-3);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-lg);
}

.default-kind {
  align-self: flex-start;
  min-width: min(100%, 12rem);
}

.kind-defaults {
  flex-basis: 100%;
  min-width: 0;
  padding-block: var(--vr-space-1);
}

.agent-head {
  flex: 0 0 var(--provider-label-width);
  display: flex;
  align-items: center;
  gap: var(--vr-space-1);
}

.profile-add {
  flex: none;
  width: 24px;
  min-width: 24px;
  height: 24px;
  min-height: 24px;
  padding: 0;
}

.agent-account {
  flex: 1 1 16rem;
  min-width: 0;
}

.multi-accounts > .agent-head,
.multi-accounts > .agent-account { flex-basis: 100%; }

.multi-accounts > .agent-head {
  padding-block: var(--vr-space-1);
  border-bottom: 1px solid var(--vr-color-border);
}

.agent-card > .editor {
  flex-basis: 100%;
}

.custom-edit {
  margin-inline-start: auto;
}

.title {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  margin: 0;
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
}

.hint {
  margin: var(--vr-space-1) 0 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.row-actions {
  display: flex;
  gap: var(--vr-space-2);
  padding-top: var(--vr-space-1);
}

.editor {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
  padding: var(--vr-space-2) 0;
}

.provider-footer { padding-inline: var(--vr-space-3); }
</style>
