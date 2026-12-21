<script setup lang="ts">
import { computed, ref, useTemplateRef, watch } from 'vue';
import { VButton, VMessage, VPopover, VSelect } from '../../../shared/ui/kit';
import { ArrowLeftRight } from '../../../shared/ui/icons';
import HarnessIcon from '../../../shared/ui/HarnessIcon.vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { toggleAt, type MenuAction } from '../../../shared/lib/menuAction';
import { defaultSubscriptionAccountOf, getClaudeProfileStatus, getSubscriptionProfileStatus, isClaudeProfile, isNamedProfile, loadedProviders, profileFamily, refreshClaudeProfile, refreshSubscriptionProfile, selectableChatProviders, useClaudeProjectOrigin, type Provider } from '../../../shared/api/providers';
import { useAiAccounts } from '../../../shared/api/connectors/ai';
import { openSettings } from '../../../shared/model/nav';
import { continueChatIn, describeError, entitySessionRef, LaunchChoiceSelect, useLaunchOptions, useSessionDock, type ProviderError } from '../../../entities/session';

const props = defineProps<{ agentId: string; currentProfile: string; repoPath: string | null; canSwitch: boolean; error?: ProviderError | null }>();
const dock = useSessionDock();
const ai = useAiAccounts();
const origin = useClaudeProjectOrigin(computed(() => props.repoPath));
const profiles = ref<readonly Provider[]>([]);
const profileId = ref<string | null>(null);
const verifiedNamed = ref(new Set<string>());
const loading = ref(false);
const busy = ref(false);
const failure = ref<string | null>(null);
const popover = useTemplateRef<InstanceType<typeof VPopover>>('popover');
const { family, model, effort } = useLaunchOptions(profileId);
const byFamily = { claude: 'Claude Code', codex: 'Codex', grok: 'Grok', antigravity: 'Antigravity' } as const;

function signedIn(id: string): boolean {
  if (isClaudeProfile(id)) {
    const status = getClaudeProfileStatus(id);
    return status?.signed_in === true || status?.gateway_configured === true;
  }
  if (isNamedProfile(id)) return getSubscriptionProfileStatus(id)?.signed_in === true;
  const account = defaultSubscriptionAccountOf(id);
  return !!account && ai.accounts.value.some(({ kind, status }) => kind === account && status === 'signed_in');
}

const profileOptions = computed(() =>
  selectableChatProviders(profiles.value, origin.value).flatMap((profile) => {
    if (profile.id === props.currentProfile || profile.found === false || !signedIn(profile.id)) return [];
    const namedFamily = profileFamily(profile.id);
    const kind = namedFamily ?? (profile.built_in && profile.on_by_default ? profile.id as keyof typeof byFamily : null);
    if (!kind || !Object.hasOwn(byFamily, kind) || (namedFamily ? !verifiedNamed.value.has(profile.id) : profile.found !== true)) return [];
    const accountLabel = namedFamily ? profile.name : t('agents.route.defaultAccount');
    const label = [byFamily[kind], accountLabel].join(' · ');
    return [{ label, value: profile.id, kind }];
  }),
);

const selected = computed(() => profileOptions.value.find(({ value }) => value === profileId.value));
const hasAvailable = computed(() => profileOptions.value.length > 0);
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
async function opened() {
  const request = ++loadId;
  profileId.value = null;
  failure.value = null;
  profiles.value = [];
  verifiedNamed.value = new Set();
  loading.value = true;
  try {
    const [available] = await Promise.all([loadedProviders(), ai.load()]);
    const named = available.filter(({ id, found, enabled, archived }) => id !== props.currentProfile && isNamedProfile(id) && enabled && !archived && found !== false);
    const checked = await Promise.allSettled(named.map(async ({ id }) => {
      await (isClaudeProfile(id) ? refreshClaudeProfile : refreshSubscriptionProfile)(id);
      return id;
    }));
    if (request === loadId) {
      verifiedNamed.value = new Set(checked.flatMap(result => result.status === 'fulfilled' ? [result.value] : []));
      profiles.value = available;
    }
  } finally {
    if (request === loadId) loading.value = false;
  }
}

async function submit() {
  const profile = selected.value;
  if (busy.value || loading.value || !profile || !props.canSwitch) return;
  busy.value = true;
  failure.value = null;
  try {
    const created = entitySessionRef(await continueChatIn(props.agentId, profile.value, model.value?.trim() || null, effort.value?.trim() || null));
    if (created) dock.openWhenListed(created);
    popover.value?.hide();
  } catch (error) {
    failure.value = describeError(error);
  } finally {
    busy.value = false;
  }
}

watch(() => props.agentId, () => popover.value?.hide());
</script>

<template>
  <VPopover ref="popover" @show="opened">
    <form class="form" data-testid="route-form" :aria-label="t('agents.route.openShort')" @submit.prevent="submit">
      <header class="heading">{{ t('agents.route.openShort') }}</header>
      <VMessage v-if="errorText" severity="warn" size="small" data-testid="route-provider-error">{{ errorText }}</VMessage>
      <p class="hint">{{ t('agents.route.profileHandoffHint') }}</p>
      <VMessage v-if="!canSwitch" severity="info" size="small">{{ t('agents.route.profileBusy') }}</VMessage>
      <div v-if="loading || profileOptions.length" class="field">
        <span v-if="selected">{{ t('agents.route.profile') }}</span>
        <VSelect v-model="profileId" :options="profileOptions" option-label="label" option-value="value" :loading="loading" :disabled="busy || loading" append-to="self" :placeholder="t('agents.route.selectProfile')" :aria-label="t('agents.route.selectProfile')" data-testid="route-profile">
          <template #option="{ option }"><span class="profile"><HarnessIcon :harness="option.kind" /><span>{{ option.label }}</span></span></template>
          <template #value="{ value, placeholder }"><span v-if="selected" class="profile"><HarnessIcon :harness="selected.kind" /><span>{{ selected.label }}</span></span><span v-else>{{ value ?? placeholder }}</span></template>
        </VSelect>
      </div>
      <div v-if="!loading && !hasAvailable" class="empty">
        <span>{{ t('agents.route.noProfiles') }}</span>
        <VButton type="button" size="small" text :label="t('agents.route.profileSettings')" @click="popover?.hide(); openSettings('providers')" />
      </div>
      <div v-if="selected" class="options">
        <div class="field"><span>{{ t('agents.launchChoice.model') }}</span><LaunchChoiceSelect v-model="model" :harness="profileId" :fallback-harness="family" field="model" :disabled="busy" append-to="self" data-testid="route-model" /></div>
        <div class="field"><span>{{ t('agents.launchChoice.effort') }}</span><LaunchChoiceSelect v-model="effort" :harness="profileId" :fallback-harness="family" field="effort" :model="model" :disabled="busy" append-to="self" data-testid="route-effort" /></div>
      </div>
      <VMessage v-if="failure" severity="error" size="small" data-testid="route-failure">{{ failure }}</VMessage>
      <footer class="actions">
        <VButton type="button" :label="t('agents.route.cancel')" text severity="secondary" size="small" :disabled="busy" @click="popover?.hide()" />
        <VButton v-if="loading || hasAvailable" type="submit" :label="t('agents.route.continueChat')" size="small" :loading="busy" :disabled="busy || !selected || !canSwitch" data-testid="route-continue" />
      </footer>
    </form>
  </VPopover>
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
