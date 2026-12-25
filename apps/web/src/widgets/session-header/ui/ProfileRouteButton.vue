<script setup lang="ts">
import { computed, onBeforeUnmount, ref, useTemplateRef, watch } from 'vue';
import { invoke, isDesktop } from '../../../bridge';
import { VButton, VMessage, VSelect, useIsPhone } from '../../../shared/ui/kit';
import SheetPopover from '../../../shared/ui/SheetPopover.vue';
import { ArrowLeftRight } from '../../../shared/ui/icons';
import HarnessIcon from '../../../shared/ui/HarnessIcon.vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { toggleAt, type MenuAction } from '../../../shared/lib/menuAction';
import { defaultSubscriptionAccountOf, getClaudeProfileStatus, getSubscriptionProfileStatus, isClaudeProfile, isNamedProfile, loadedProviders, profileFamily, refreshClaudeProfile, refreshSubscriptionProfile, selectableChatProviders, useClaudeProjectOrigin, type Provider } from '../../../shared/api/providers';
import { useAiAccounts, type AiKind, type AiView } from '../../../shared/api/connectors/ai';
import { openSettings } from '../../../shared/model/nav';
import { continueChatIn, describeError, entitySessionRef, LaunchChoiceSelect, useLaunchOptions, useSessionDock, type ProviderError } from '../../../entities/session';

const props = defineProps<{ agentId: string; currentProfile: string; repoPath: string | null; canSwitch: boolean; error?: ProviderError | null }>();
const dock = useSessionDock();
const ai = useAiAccounts();
const origin = useClaudeProjectOrigin(computed(() => props.repoPath));
const profiles = ref<readonly Provider[]>([]);
const profileId = ref<string | null>(null);
const verifiedNamed = ref(new Set<string>());
const failedNamed = ref(new Set<string>());
type SignInCheck = 'signed_in' | 'signed_out' | 'unknown';
const defaultChecks = ref(new Map<string, SignInCheck>());
const checkingDefault = ref<string | null>(null);
const checkingAccounts = ref(false);
const lastChecked = ref<string | null>(null);
const loading = ref(false);
const busy = ref(false);
const failure = ref<string | null>(null);
const phone = useIsPhone();
const popover = useTemplateRef<InstanceType<typeof SheetPopover>>('popover');
const { family, model, effort } = useLaunchOptions(profileId);
const byFamily = { claude: 'Claude Code', codex: 'Codex', grok: 'Grok', antigravity: 'Antigravity' } as const;

function namedSignedIn(id: string): boolean {
  if (isClaudeProfile(id)) {
    const status = getClaudeProfileStatus(id);
    return status?.signed_in === true || status?.gateway_configured === true;
  }
  return getSubscriptionProfileStatus(id)?.signed_in === true;
}

const eligibleProfiles = computed(() => selectableChatProviders(profiles.value, origin.value)
  .filter(({ id, found }) => id !== props.currentProfile && found !== false));

const profileOptions = computed(() => eligibleProfiles.value.flatMap((profile) => {
  const namedFamily = profileFamily(profile.id);
  const kind = namedFamily ?? (profile.built_in && profile.on_by_default ? profile.id as keyof typeof byFamily : null);
  if (!kind || !Object.hasOwn(byFamily, kind)) return [];
  const name = byFamily[kind];
  if (namedFamily) {
    if (!verifiedNamed.value.has(profile.id) || !namedSignedIn(profile.id)) return [];
    return [{ label: [name, profile.name].join(' · '), value: profile.id, kind, name, ready: true }];
  }
  const account = defaultSubscriptionAccountOf(profile.id);
  if (!account || profile.found !== true) return [];
  const ready = isDesktop
    ? defaultChecks.value.get(profile.id) === 'signed_in'
    : ai.accounts.value.some((view) => view.kind === account && view.status === 'signed_in');
  if (!isDesktop && !ready) return [];
  const label = ready ? [name, t('agents.route.defaultAccount')].join(' · ') : t('agents.route.checkAccount', { name });
  return [{ label, value: profile.id, kind, name, ready }];
}));

const selected = computed(() => profileOptions.value.find(({ value, ready }) => value === profileId.value && ready));
const hasAvailable = computed(() => profileOptions.value.length > 0);
const checkingName = computed(() => profileOptions.value.find(({ value }) => value === checkingDefault.value)?.name);
const signInNote = computed(() => {
  const id = lastChecked.value;
  const profile = profileOptions.value.find(({ value }) => value === id);
  const status = id && defaultChecks.value.get(id);
  if (!profile || !status || status === 'signed_in' || checkingDefault.value) return null;
  return t(status === 'signed_out' ? 'agents.route.accountSignedOut' : 'agents.route.accountCheckFailed', { name: profile.name });
});
const retryNamedIds = computed(() => eligibleProfiles.value.flatMap(({ id }) => failedNamed.value.has(id) ? [id] : []));
const canChoose = computed(() => !loading.value && !busy.value && !checkingDefault.value);
const errorText = computed(() => props.error ? [t(`agents.route.errorKind.${props.error.kind}`), props.error.message].join(': ') : null);
const item = computed<MenuAction>(() => ({
  label: t('agents.route.openShort'),
  hint: errorText.value ?? undefined,
  icon: ArrowLeftRight,
  testid: 'session-menu-route',
  run: (anchor) => toggleAt(popover.value, anchor),
}));
defineExpose({ item });

let loadId = 0;
function closed() {
  loadId++;
  checkingDefault.value = null;
  checkingAccounts.value = false;
}
onBeforeUnmount(closed);

async function checkNamed(ids: string[], request: number) {
  const checked = await Promise.allSettled(ids.map(async (id) => {
    await (isClaudeProfile(id) ? refreshClaudeProfile : refreshSubscriptionProfile)(id);
  }));
  if (request !== loadId) return;
  const verified = new Set(verifiedNamed.value);
  const failed = new Set(failedNamed.value);
  checked.forEach((result, index) => {
    const id = ids[index];
    if (!id) return;
    if (result.status === 'fulfilled') {
      verified.add(id);
      failed.delete(id);
    } else {
      verified.delete(id);
      failed.add(id);
    }
  });
  verifiedNamed.value = verified;
  failedNamed.value = failed;
}

function staleBuiltInAccounts(available: readonly Provider[]): AiKind[] {
  const kinds = new Set<AiKind>();
  for (const profile of selectableChatProviders(available, origin.value)) {
    if (profile.id === props.currentProfile || profile.found !== true || !profile.built_in || !profile.on_by_default) continue;
    const account = defaultSubscriptionAccountOf(profile.id);
    if (!account) continue;
    const status = ai.accounts.value.find((view) => view.kind === account)?.status;
    if (!status || status === 'unchecked' || status === 'unreachable' || status === 'error') kinds.add(account);
  }
  return [...kinds];
}

async function opened() {
  const request = ++loadId;
  profileId.value = null;
  failure.value = null;
  profiles.value = [];
  verifiedNamed.value = new Set();
  failedNamed.value = new Set();
  defaultChecks.value = new Map();
  checkingDefault.value = null;
  checkingAccounts.value = false;
  lastChecked.value = null;
  loading.value = true;
  try {
    const [available] = await Promise.all([loadedProviders(), isDesktop ? undefined : ai.load()]);
    if (request !== loadId) return;
    const named = available.flatMap(({ id, found, enabled, archived }) =>
      id !== props.currentProfile && isNamedProfile(id) && enabled && !archived && found !== false ? [id] : []);
    await checkNamed(named, request);
    if (request !== loadId) return;
    profiles.value = available;
    if (!isDesktop) {
      const stale = staleBuiltInAccounts(available);
      if (stale.length) {
        checkingAccounts.value = true;
        loading.value = false;
        try {
          await Promise.allSettled(stale.map((kind) => ai.recheck(kind)));
        } finally {
          if (request === loadId) checkingAccounts.value = false;
        }
      }
    }
  } finally {
    if (request === loadId) loading.value = false;
  }
}

async function retryNamed() {
  if (!canChoose.value || !retryNamedIds.value.length) return;
  const request = loadId;
  loading.value = true;
  try {
    await checkNamed(retryNamedIds.value, request);
  } finally {
    if (request === loadId) loading.value = false;
  }
}

async function checkDefault(id: string): Promise<boolean> {
  const account = defaultSubscriptionAccountOf(id);
  if (!isDesktop || !account || checkingDefault.value || !profileOptions.value.some(({ value }) => value === id)) return false;
  const request = loadId;
  checkingDefault.value = id;
  lastChecked.value = id;
  let status: SignInCheck = 'unknown';
  try {
    const view = await invoke<AiView>('ai_refresh', { kind: account });
    if (view.kind === account && view.method === 'cli' && (view.status === 'signed_in' || view.status === 'signed_out')) status = view.status;
  } catch {
  }
  if (request !== loadId) return false;
  defaultChecks.value = new Map(defaultChecks.value).set(id, status);
  checkingDefault.value = null;
  return status === 'signed_in';
}

async function chooseProfile(id: string | null) {
  if (!id || !canChoose.value) return;
  const option = profileOptions.value.find(({ value }) => value === id);
  if (!option) return;
  const request = loadId;
  if ((option.ready || await checkDefault(id)) && request === loadId) {
    lastChecked.value = null;
    profileId.value = id;
  }
}

async function submit() {
  const profile = selected.value;
  if (!canChoose.value || !profile || !props.canSwitch) return;
  const request = loadId;
  const source = props.agentId;
  busy.value = true;
  failure.value = null;
  try {
    if (isDesktop && defaultSubscriptionAccountOf(profile.value) && !await checkDefault(profile.value)) return;
    if (request !== loadId || source !== props.agentId || selected.value?.value !== profile.value || !props.canSwitch) return;
    const created = entitySessionRef(await continueChatIn(source, profile.value, model.value?.trim() || null, effort.value?.trim() || null));
    if (created) dock.openWhenListed(created);
    if (request === loadId) popover.value?.hide();
  } catch (error) {
    if (request === loadId) failure.value = describeError(error);
  } finally {
    busy.value = false;
  }
}

watch(() => [props.agentId, props.currentProfile, props.repoPath], () => {
  closed();
  popover.value?.hide();
});
</script>

<template>
  <SheetPopover ref="popover" :label="t('agents.route.openShort')" :title="t('agents.route.openShort')" @show="opened" @hide="closed">
    <form class="form" data-testid="route-form" :aria-label="t('agents.route.openShort')" @submit.prevent="submit">
      <header v-if="!phone" class="heading">{{ t('agents.route.openShort') }}</header>
      <VMessage v-if="errorText" severity="warn" data-testid="route-provider-error">{{ errorText }}</VMessage>
      <p class="hint">{{ t('agents.route.profileHandoffHint') }}</p>
      <VMessage v-if="!canSwitch" severity="info">{{ t('agents.route.profileBusy') }}</VMessage>
      <div v-if="loading || checkingAccounts || profileOptions.length" class="field">
        <span v-if="selected">{{ t('agents.route.profile') }}</span>
        <VSelect :model-value="selected?.value ?? null" @update:model-value="chooseProfile" :options="profileOptions" option-label="label" option-value="value" :loading="loading || checkingAccounts || !!checkingDefault" :disabled="!canChoose || (checkingAccounts && !profileOptions.length)" append-to="self" :placeholder="t('agents.route.selectProfile')" :aria-label="t('agents.route.selectProfile')" data-testid="route-profile">
          <template #option="{ option }"><span class="profile"><HarnessIcon :harness="option.kind" /><span>{{ option.label }}</span></span></template>
          <template #value="{ placeholder }"><span v-if="selected" class="profile"><HarnessIcon :harness="selected.kind" /><span>{{ selected.label }}</span></span><span v-else>{{ placeholder }}</span></template>
        </VSelect>
      </div>
      <p v-if="checkingName" class="hint" role="status" data-testid="route-auth-checking">{{ t('agents.route.accountChecking', { name: checkingName }) }}</p>
      <p v-else-if="checkingAccounts" class="hint" role="status" data-testid="route-accounts-checking">{{ t('agents.route.accountsChecking') }}</p>
      <VMessage v-else-if="signInNote" severity="warn" data-testid="route-auth-result">{{ signInNote }}</VMessage>
      <div v-if="!loading && retryNamedIds.length" class="empty">
        <VMessage severity="warn" data-testid="route-named-auth-unknown">{{ t('agents.route.namedCheckFailed') }}</VMessage>
        <VButton type="button" size="small" text :disabled="!canChoose" :label="t('agents.route.retryCheck')" @click="retryNamed" />
      </div>
      <div v-if="!loading && !checkingAccounts && !hasAvailable" class="empty">
        <span v-if="!retryNamedIds.length">{{ t('agents.route.noProfiles') }}</span>
        <VButton type="button" size="small" text :label="t('agents.route.profileSettings')" @click="popover?.hide(); openSettings('providers')" />
      </div>
      <div v-if="selected" class="options">
        <div class="field"><span>{{ t('agents.launchChoice.model') }}</span><LaunchChoiceSelect v-model="model" :harness="profileId" :fallback-harness="family" field="model" :disabled="busy" append-to="self" data-testid="route-model" /></div>
        <div class="field"><span>{{ t('agents.launchChoice.effort') }}</span><LaunchChoiceSelect v-model="effort" :harness="profileId" :fallback-harness="family" field="effort" :model="model" :disabled="busy" append-to="self" data-testid="route-effort" /></div>
      </div>
      <VMessage v-if="failure" severity="error" data-testid="route-failure">{{ failure }}</VMessage>
      <footer class="actions">
        <VButton type="button" :label="t('agents.route.cancel')" text severity="secondary" size="small" :disabled="busy" @click="popover?.hide()" />
        <VButton v-if="loading || checkingAccounts || hasAvailable" type="submit" :label="t('agents.route.continueChat')" size="small" :loading="busy" :disabled="!canChoose || !selected || !canSwitch" data-testid="route-continue" />
      </footer>
    </form>
  </SheetPopover>
</template>

<style scoped>
.form { display: grid; min-width: 0; gap: var(--vr-space-3); width: min(390px, 79vw); }
.heading { font-weight: 600; }
.hint { color: var(--vr-color-text-subtle); font-size: var(--vr-font-size-xs); margin: 0; }
.options { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 8rem), 1fr)); gap: var(--vr-space-2); }
.field { display: grid; gap: var(--vr-space-1); min-width: 0; }
.field > span, .empty { color: var(--vr-color-text-subtle); font-size: var(--vr-font-size-xs); }
.profile { display: flex; align-items: center; gap: var(--vr-space-2); min-width: 0; }
.profile > span { overflow: hidden; text-overflow: ellipsis; }
.actions { display: flex; justify-content: flex-end; gap: var(--vr-space-2); }
</style>
