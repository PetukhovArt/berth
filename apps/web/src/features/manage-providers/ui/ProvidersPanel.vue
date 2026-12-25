<script setup lang="ts">
import { computed, nextTick, onMounted, ref, useTemplateRef } from 'vue';
import { VButton, VDialog, VInputText, VMessage, VSelect, vTooltip, VIconButton } from '../../../shared/ui/kit';
import { Pencil, Plus } from '../../../shared/ui/icons';
import HarnessIcon from '../../../shared/ui/HarnessIcon.vue';
import { describeLaunchUnavailability, preferredProfileId, resolveLaunchChoice, useAction } from '../../../entities/session';
import { useSettings } from '../../../shared/config/settings/store';
import ProfileDefaults from './ProfileDefaults.vue';
import AiAccounts from './AiAccounts.vue';
import ClaudeAccounts from './ClaudeAccounts.vue';
import SubscriptionAccounts from './SubscriptionAccounts.vue';
import { isDesktop } from '../../../bridge';
import { useAiAccounts, type AiKind } from '../../../shared/api/connectors/ai';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { SUBSCRIPTION_FAMILIES, isNamedProfile, isOfferedProvider, profileFamily, reloadProviders, removeAcpProvider, saveAcpProvider, useProviders, type Provider, type SubscriptionFamily } from '../../../shared/api/providers';

const { t } = useI18n();
const { values, loaded, ioError, launchSettingsReady, set } = useSettings();
const providers = useProviders();
const providerLoading = ref(true);
const preferred = computed(() => preferredProfileId(values.value));
const defaultOptions = computed(() => {
  const options = providers.value.filter((provider) => provider.acp && isOfferedProvider(provider)).map((provider) => {
    const family = profileFamily(provider.id);
    const familyName = family ? providers.value.find(({ id }) => id === family)?.name ?? family : null;
    return {
      value: provider.id,
      label: familyName ? `${familyName} · ${provider.name}` : provider.name,
      disabled: !provider.enabled || !!provider.archived || provider.found === false,
    };
  });
  if (!options.some(({ value }) => value === preferred.value)) options.push({ value: preferred.value, label: preferred.value, disabled: true });
  return options;
});
const unavailableDefault = computed(() => {
  if (providerLoading.value || !launchSettingsReady.value) return '';
  const result = resolveLaunchChoice(preferred.value, providers.value, providers.value);
  return result.mode === 'unavailable' ? describeLaunchUnavailability(result) : '';
});
function pickDefaultProfile(next: unknown) {
  if (!launchSettingsReady.value || providerLoading.value) return;
  const option = defaultOptions.value.find(({ value, disabled }) => value === next && !disabled);
  if (option) set('sessions.default_profile', option.value);
}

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
const ai = useAiAccounts();
const { accounts } = ai;
const CLI_NAMES: Readonly<Record<string, AiKind | undefined>> = { claude: 'claude', codex: 'codex', antigravity: 'antigravity', grok: 'grok_build' };
const groups = computed(() => {
  const groups = new Map<string, { id: string; name: string; kinds: AiKind[]; provider: Provider | null }>();
  for (const provider of providers.value.filter((provider) => isOfferedProvider(provider) && !isNamedProfile(provider.id))) {
    const kind = CLI_NAMES[provider.id];
    const id = kind ?? provider.id;
    const group = groups.get(id) ?? { id, name: provider.name, kinds: kind ? [kind] : [], provider: null };
    group.provider = provider;
    groups.set(id, group);
  }
  for (const account of accounts.value) {
    if (account.method === 'cli' && Object.values(CLI_NAMES).includes(account.kind) && !groups.has(account.kind)) groups.set(account.kind, { id: account.kind, name: account.label, kinds: [account.kind], provider: null });
  }
  return [...groups.values()].map((group) => {
    const account = accounts.value.find((entry) => group.kinds.includes(entry.kind));
    return {
      ...group,
      name: account?.label ?? group.name,
      profileId: group.provider?.id ?? (group.id === 'grok_build' ? 'grok' : group.id),
      hasAccount: !!account,
      custom: group.provider?.acp && !group.provider.built_in ? group.provider : null,
    };
  });
});
onMounted(() => {
  void reloadProviders().finally(() => { providerLoading.value = false; });
  void ai.refresh();
});

type AcpEditor = {
  open: boolean;
  id: string;
  name: string;
  command: string;
  args: string;
} & ({ mode: 'create' } | { mode: 'edit'; confirmRemove: boolean });

const editor = ref<AcpEditor | null>(null);
const { error, busy, run, clear } = useAction();
const addButton = useTemplateRef<{ $el: HTMLElement }>('addButton');
const editorForm = useTemplateRef<HTMLFormElement>('editorForm');
const removeButton = useTemplateRef<{ $el: HTMLElement }>('removeButton');
const removeCancel = useTemplateRef<{ $el: HTMLElement }>('removeCancel');
let opener: HTMLElement | null = null;

const idError = computed(() => {
  const draft = editor.value;
  if (!draft || draft.mode === 'edit' || !draft.id.trim()) return null;
  const id = draft.id.trim();
  if (!/^[a-z0-9_-]{1,40}$/.test(id)) return t('settings.providers.invalidId');
  if (isNamedProfile(id) || providers.value.some((provider) => provider.id === id)) return t('settings.providers.duplicateId');
  return null;
});
const canSave = computed(() => !!editor.value?.id.trim() && !!editor.value.command.trim() && !idError.value && !busy.value);

function startEdit(provider: Provider | null, event: MouseEvent) {
  if (editor.value || busy.value) return;
  opener = event.currentTarget instanceof HTMLElement ? event.currentTarget : null;
  clear();
  editor.value = provider
    ? { open: true, mode: 'edit', id: provider.id, name: provider.name, command: provider.program ?? '', args: (provider.args ?? []).join(' '), confirmRemove: false }
    : { open: true, mode: 'create', id: '', name: '', command: '', args: '' };
}

function closeEditor() {
  if (editor.value && !busy.value) editor.value.open = false;
}

function finishClose() {
  if (!editor.value || editor.value.open) return;
  editor.value = null;
  clear();
  const target = opener?.isConnected ? opener : addButton.value?.$el;
  opener = null;
  target?.focus();
}

async function runEditorAction(operation: () => Promise<void>) {
  const result = run(operation);
  await nextTick();
  if (busy.value) editorForm.value?.focus();
  if (await result) closeEditor();
}

async function saveEdit() {
  const draft = editor.value;
  if (!draft?.open || !canSave.value || (draft.mode === 'edit' && draft.confirmRemove)) return;
  const payload = { id: draft.id.trim(), name: draft.name.trim(), command: draft.command.trim(), args: draft.args.split(/\s+/).filter(Boolean) };
  const creating = draft.mode === 'create';
  await runEditorAction(async () => {
    if (creating) {
      await reloadProviders();
      if (!providers.value.length) throw new Error(t('settings.providers.loadFailed'));
      if (providers.value.some((provider) => provider.id === payload.id)) throw new Error(t('settings.providers.duplicateId'));
    }
    await saveAcpProvider(payload, creating);
  });
}

async function confirmRemove() {
  if (editor.value?.mode === 'edit' && !busy.value) {
    clear();
    editor.value.confirmRemove = true;
    await nextTick();
    removeCancel.value?.$el.focus();
  }
}

async function cancelRemove() {
  if (editor.value?.mode === 'edit' && !busy.value) {
    clear();
    editor.value.confirmRemove = false;
    await nextTick();
    removeButton.value?.$el.focus();
  }
}

async function remove() {
  const draft = editor.value;
  if (draft?.mode !== 'edit' || !draft.confirmRemove || busy.value) return;
  await runEditorAction(() => removeAcpProvider(draft.id));
}
</script>

<template>
  <div class="providers" data-testid="providers-panel">
    <div class="providers-head">
      <p class="hint">{{ t('settings.providers.description') }}</p>
      <VButton ref="addButton" class="provider-add" :label="t('settings.providers.add')" size="small" severity="secondary" outlined data-testid="provider-add" @click="startEdit(null, $event)">
        <template #icon><Plus :size="14" aria-hidden="true" /></template>
      </VButton>
    </div>
    <div class="vr-form-field default-kind">
      <label for="settings-default-agent-kind">{{ t('settings.providers.defaultProfile') }}</label>
      <VSelect
        :model-value="preferred"
        :options="defaultOptions"
        option-label="label"
        option-value="value"
        option-disabled="disabled"
        :disabled="!launchSettingsReady || providerLoading"
        input-id="settings-default-agent-kind"
        data-testid="settings-default-agent-kind"
        @update:model-value="pickDefaultProfile"
      >
        <template #value><span class="vr-truncate selected-profile-label">{{ defaultOptions.find((option) => option.value === preferred)?.label }}</span></template>
      </VSelect>
      <VMessage v-if="unavailableDefault" severity="warn" data-testid="settings-default-profile-unavailable">{{ unavailableDefault }}</VMessage>
      <VMessage v-else-if="!launchSettingsReady && (loaded || ioError)" severity="warn">{{ t('agents.newSession.launchSettingsUnavailable') }}</VMessage>
    </div>
    <section v-for="group in groups" :key="group.id" class="agent-card" :class="{ 'multi-accounts': hasProfiles(group.id) }" :data-testid="`agent-settings-${group.id}`">
      <div v-if="isDesktop && familyOf(group.id)" class="agent-head" :class="{ 'single-account-head': !hasProfiles(group.id) }">
        <h2 v-if="hasProfiles(group.id)" class="title">
          <HarnessIcon v-if="group.kinds.length" :harness="group.kinds[0] ?? group.id" :size="16" aria-hidden="true" />
          <span>{{ group.name }}</span>
        </h2>
        <VIconButton
          class="profile-add"
          :label="t('settings.claudeAccounts.add')"
          :disabled="profileControl(group.id)?.busy"
          :data-testid="`${familyOf(group.id)}-profile-add`"
          @click="profileControl(group.id)?.addProfile()"
        >
          <template #icon><Plus :size="12" aria-hidden="true" /></template>
        </VIconButton>
      </div>
      <AiAccounts v-if="group.hasAccount" class="agent-account" :kinds="group.kinds" inline>
        <template #profile>
          <ProfileDefaults :id="group.profileId" :label="hasProfiles(group.id) ? t('settings.claudeAccounts.personal') : group.name" />
        </template>
      </AiAccounts>
      <ProfileDefaults v-else :id="group.profileId" :label="hasProfiles(group.id) ? t('settings.claudeAccounts.personal') : group.name" class="agent-account" />
      <ClaudeAccounts v-if="group.id === 'claude' && isDesktop" ref="claudeAccounts" />
      <template v-if="isDesktop">
        <SubscriptionAccounts v-for="family in SUBSCRIPTION_FAMILIES.filter((family) => family === subscriptionFamily(group.id))" :key="family" :family="family" ref="subscriptionAccounts" />
      </template>
      <VButton v-if="group.custom" v-tooltip="t('settings.providers.edit')" :aria-label="t('settings.providers.edit')" class="custom-edit vr-compact-icon" size="small" severity="secondary" outlined :data-testid="`provider-edit-${group.custom.id}`" @click="startEdit(group.custom, $event)">
        <template #icon><Pencil :size="14" aria-hidden="true" /></template>
      </VButton>
    </section>
    <VDialog
      :visible="editor?.open ?? false"
      modal
      :header="t(editor?.mode === 'edit' ? 'settings.providers.editTitle' : 'settings.providers.add')"
      :style="{ width: 'min(32rem, calc(100vw - 2rem))' }"
      :draggable="false"
      :closable="!busy"
      :close-on-escape="!busy"
      class="acp-provider-dialog"
      data-testid="provider-dialog"
      @update:visible="visible => { if (!visible) closeEditor(); }"
      @after-hide="finishClose"
    >
      <form v-if="editor" ref="editorForm" class="editor vr-control-surface" tabindex="-1" :aria-busy="busy" :data-testid="editor.mode === 'create' ? 'provider-editor-new' : `provider-editor-${editor.id}`" @submit.prevent="saveEdit">
        <div class="identity-fields">
          <label class="vr-form-field">
            <span>{{ t('settings.providers.id') }}</span>
            <VInputText v-model="editor.id" :autofocus="editor.mode === 'create'" :readonly="editor.mode === 'edit'" :disabled="busy" maxlength="40" :aria-required="editor.mode === 'create'" :aria-invalid="!!idError || undefined" aria-describedby="provider-id-hint" data-testid="provider-draft-id" />
            <span id="provider-id-hint" class="hint" :class="{ 'field-error': idError }" :role="idError ? 'alert' : undefined">{{ idError ?? t(editor.mode === 'edit' ? 'settings.providers.idImmutable' : 'settings.providers.idHint') }}</span>
          </label>
          <label class="vr-form-field">
            <span>{{ t('settings.providers.name') }}</span>
            <VInputText v-model="editor.name" :autofocus="editor.mode === 'edit'" :disabled="busy" aria-describedby="provider-name-hint" data-testid="provider-draft-name" />
            <span id="provider-name-hint" class="hint">{{ t('settings.providers.nameHint') }}</span>
          </label>
        </div>
        <label class="vr-form-field">
          <span>{{ t('settings.providers.command') }}</span>
          <VInputText v-model="editor.command" :disabled="busy" aria-required="true" aria-describedby="provider-command-hint provider-secrets-hint" data-testid="provider-draft-command" />
          <span id="provider-command-hint" class="hint">{{ t('settings.providers.commandHint') }}</span>
        </label>
        <label class="vr-form-field">
          <span>{{ t('settings.providers.args') }}</span>
          <VInputText v-model="editor.args" :disabled="busy" aria-describedby="provider-args-hint provider-secrets-hint" data-testid="provider-draft-args" />
          <span id="provider-args-hint" class="hint">{{ t('settings.providers.argsHint') }}</span>
        </label>
        <p id="provider-secrets-hint" class="hint">{{ t('settings.providers.secretsHint') }}</p>
        <VMessage v-if="error" severity="error" data-testid="providers-error">{{ error }}</VMessage>
        <VMessage v-if="editor.mode === 'edit' && editor.confirmRemove" severity="warn" data-testid="provider-remove-warning">{{ t('settings.providers.removeConfirm', { id: editor.id }) }}</VMessage>
        <div class="row-actions">
          <template v-if="editor.mode === 'edit' && editor.confirmRemove">
            <VButton ref="removeCancel" type="button" :label="t('settings.providers.cancel')" severity="secondary" text :disabled="busy" data-testid="provider-remove-cancel" @click="cancelRemove" />
            <VButton type="button" :label="t('settings.providers.remove')" severity="danger" :disabled="busy" :loading="busy" data-testid="provider-remove-confirm" @click="remove" />
          </template>
          <template v-else>
            <VButton v-if="editor.mode === 'edit'" ref="removeButton" type="button" class="remove-action" :label="t('settings.providers.remove')" severity="secondary" text :disabled="busy" :data-testid="`provider-remove-${editor.id}`" @click="confirmRemove" />
            <VButton type="button" :label="t('settings.providers.cancel')" severity="secondary" text :disabled="busy" data-testid="provider-draft-cancel" @click="closeEditor" />
            <VButton type="submit" :label="t(editor.mode === 'create' ? 'settings.providers.addSubmit' : 'settings.providers.save')" :disabled="!canSave" :loading="busy" data-testid="provider-draft-save" />
          </template>
        </div>
      </form>
    </VDialog>
  </div>
</template>

<style scoped>
.selected-profile-label { display: block; min-width: 0; max-width: 100%; }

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
  max-width: 100%;
}

.agent-head {
  flex: 0 0 var(--provider-label-width);
  display: flex;
  align-items: center;
  gap: var(--vr-space-1);
}

.single-account-head { flex: 0 0 auto; order: 1; margin-inline-start: auto; }

.profile-add {
  flex: none;
  width: 24px;
  height: 24px;
  padding: 0;
}

.agent-account {
  flex: 1 1 0;
  min-width: 0;
}

.multi-accounts > .agent-head,
.multi-accounts > .agent-account { flex-basis: 100%; }

.multi-accounts > .agent-head {
  padding-block: var(--vr-space-1);
  border-bottom: 1px solid var(--vr-color-border);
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
  flex-wrap: wrap;
  justify-content: flex-end;
  gap: var(--vr-space-2);
  padding-top: var(--vr-space-2);
}

.editor {
  display: grid;
  gap: var(--vr-space-3);
  min-width: 0;
}

.identity-fields {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 12rem), 1fr));
  gap: var(--vr-space-3);
}

.editor :deep(input) {
  width: 100%;
  min-width: 0;
}

.editor .hint { margin: 0; }
.field-error { color: var(--vr-color-danger); }
.remove-action { margin-inline-end: auto; }
.providers-head {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--vr-space-2);
}

.provider-add { flex: none; margin-inline-start: auto; }

:root[data-vr-viewport='phone'] .default-kind {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  align-items: center;
  gap: var(--vr-space-2) var(--vr-space-3);
  width: 100%;
}

:root[data-vr-viewport='phone'] .default-kind > label {
  color: var(--vr-color-text);
  font-size: var(--vr-font-size-label);
  font-weight: 500;
}

:root[data-vr-viewport='phone'] .default-kind > .p-select {
  max-inline-size: min(12rem, 52vw);
}

:root[data-vr-viewport='phone'] .default-kind > .p-message {
  grid-column: 1 / -1;
}

@media (pointer: coarse) {
  .agent-head .profile-add { width: var(--vr-size-touch); min-width: var(--vr-size-touch); min-height: var(--vr-size-touch); }
  .providers-head,
  .custom-edit,
  :global(.acp-provider-dialog) {
    --vr-size-control: var(--vr-size-touch);
    --vr-row-min: var(--vr-size-touch);
  }
}
</style>
