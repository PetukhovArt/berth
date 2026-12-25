import { computed, shallowRef, watch, type Ref, type ShallowRef } from 'vue';
import { hasBackend, invoke, isDesktop } from '../../bridge';
import type { AiKind } from './connectors/types';
import { gitScopesAllowOrigin, type GitOriginScope } from './claudeProjectScopes';

export type ProfileQuotaConfig = { source: 'none' | 'omnistat'; url: string; dailyLimitUsd?: number | null };

export type Provider = { id: string; name: string; acp: boolean; enabled: boolean; command: string | null; program: string | null; args: string[] | null; built_in: boolean; on_by_default: boolean; found: boolean | null; git_hosts?: string[] | null; archived?: boolean; limits?: ProfileQuotaConfig | null };

export const isClaudeProfile = (id: string) => /^claude-profile-[0-9a-hjkmnp-tv-z]{26}$/.test(id);
export const isCodexProfile = (id: string) => /^codex-profile-[0-9a-hjkmnp-tv-z]{26}$/.test(id);
export const SUBSCRIPTION_FAMILIES = ['codex', 'grok', 'antigravity'] as const;
export type SubscriptionFamily = (typeof SUBSCRIPTION_FAMILIES)[number];
export const profileFamily = (id: string): 'claude' | SubscriptionFamily | null =>
  isClaudeProfile(id) ? 'claude' : isCodexProfile(id) ? 'codex'
    : /^grok-profile-[0-9a-hjkmnp-tv-z]{26}$/.test(id) ? 'grok'
    : /^antigravity-profile-[0-9a-hjkmnp-tv-z]{26}$/.test(id) ? 'antigravity' : null;
export const isNamedProfile = (id: string) => profileFamily(id) !== null;

const DEFAULT_SUBSCRIPTION_ACCOUNT = new Map<string, AiKind>([['claude', 'claude'], ['codex', 'codex'], ['grok', 'grok_build'], ['antigravity', 'antigravity']]);
export const defaultSubscriptionAccountOf = (id: string) => DEFAULT_SUBSCRIPTION_ACCOUNT.get(id);
export const isDefaultSubscriptionAccount = (kind: AiKind) => [...DEFAULT_SUBSCRIPTION_ACCOUNT.values()].includes(kind);
const OFFERED_AGENT_IDS: ReadonlySet<string> = new Set(DEFAULT_SUBSCRIPTION_ACCOUNT.keys());

export function isOfferedProvider(provider: Provider): boolean {
  return isNamedProfile(provider.id) || OFFERED_AGENT_IDS.has(provider.id) || (provider.acp && !provider.built_in);
}

type SubscriptionProfileStatus = { signed_in: boolean; email: string | null; plan: string | null };
const subscriptionStatuses = shallowRef<ReadonlyMap<string, SubscriptionProfileStatus>>(new Map());
export const getSubscriptionProfileStatus = (id: string) => subscriptionStatuses.value.get(id);

export async function refreshSubscriptionProfile(id: string): Promise<void> {
  const command = isCodexProfile(id) ? 'codex_profile_status' : 'cli_profile_status';
  const result = await invoke<SubscriptionProfileStatus>(command, { id });
  subscriptionStatuses.value = new Map(subscriptionStatuses.value).set(id, result);
}

export async function setSubscriptionProfileArchived(id: string, archived: boolean): Promise<void> {
  await invoke<void>('subscription_profile_archive', { id, archived });
  await reloadProviders();
}

export async function saveSubscriptionProfile(family: SubscriptionFamily, id: string | null, name: string): Promise<string> {
  const saved = family === 'codex'
    ? await invoke<string>('codex_profile_save', { id, name })
    : await invoke<string>('cli_profile_save', { family, id, name });
  await reloadProviders();
  return saved;
}

export const subscriptionProfileLoginCommand = (id: string) =>
  invoke<string>(isCodexProfile(id) ? 'codex_profile_login_command' : 'cli_profile_login_command', { id });

type ClaudeProfileStatus = { signed_in: boolean; gateway: boolean; gateway_configured: boolean; email: string | null };
const claudeStatuses = shallowRef<ReadonlyMap<string, ClaudeProfileStatus>>(new Map());
export const getClaudeProfileStatus = (id: string) => claudeStatuses.value.get(id);

export async function refreshClaudeProfile(id: string): Promise<void> {
  const result = await invoke<ClaudeProfileStatus>('claude_profile_status', { id });
  claudeStatuses.value = new Map(claudeStatuses.value).set(id, result);
}

export type ClaudeScopeChange = { gitHosts: string[] | null; allowUnrestricted?: true };

export async function saveClaudeProfile(id: string | null, name: string, scope: ClaudeScopeChange, limits?: ProfileQuotaConfig): Promise<string> {
  const saved = await invoke<string>('claude_profile_save', { id, name, ...scope, limits });
  await reloadProviders();
  return saved;
}

export const readClaudeProjectOrigin = (repo: string) => invoke<GitOriginScope | null>('claude_profile_git_origin', { repo });

export function useClaudeProjectOrigin(path: Readonly<Ref<string | null>>) {
  const origin = shallowRef<GitOriginScope | null | undefined>(null);
  watch(path, (repo, _, onCleanup) => {
    if (!isDesktop || !repo) {
      origin.value = null;
      return;
    }
    origin.value = undefined;
    let active = true;
    onCleanup(() => { active = false; });
    void readClaudeProjectOrigin(repo).catch(() => null).then((result) => {
      if (active) origin.value = result;
    });
  }, { immediate: true });
  return origin;
}

export const profileMatchesOrigin = (profile: Provider, origin: GitOriginScope | null | undefined) =>
  gitScopesAllowOrigin(profile.git_hosts, origin);

export function selectableChatProviders(rows: readonly Provider[], origin: GitOriginScope | null | undefined): Provider[] {
  return rows.filter((provider) => provider.acp && provider.enabled && !provider.archived && isOfferedProvider(provider) && profileMatchesOrigin(provider, origin));
}

async function remoteLaunchProfiles(repo: string): Promise<Provider[]> {
  if (isDesktop || !hasBackend || !repo) return [];
  const rows = await invoke<Pick<Provider, 'id' | 'name' | 'found'>[]>('claude_launch_profiles', { repo }).catch(() => []);
  return rows.map(row => ({
    ...row, acp: true, enabled: true, built_in: true, on_by_default: false,
    command: null, program: null, args: null,
  }));
}

export async function loadLaunchProviders(repo: string): Promise<{ providers: readonly Provider[]; selectableProviders: readonly Provider[] }> {
  const [all, origin, remote] = await Promise.all([
    loadedProviders(),
    isDesktop && repo ? readClaudeProjectOrigin(repo).catch(() => null) : Promise.resolve(null),
    remoteLaunchProfiles(repo),
  ]);
  const providers = [...all, ...remote];
  return { providers, selectableProviders: selectableChatProviders(providers, origin) };
}
export function useLaunchProviders(path: Readonly<Ref<string | null>>) {
  const all = useProviders();
  const origin = useClaudeProjectOrigin(path);
  const profiles = shallowRef<Provider[] | null>([]);
  watch(path, (repo, _, onCleanup) => {
    if (isDesktop || !hasBackend || !repo) {
      profiles.value = [];
      return;
    }
    profiles.value = null;
    let current = true;
    onCleanup(() => { current = false; });
    void remoteLaunchProfiles(repo).then(rows => {
      if (current) profiles.value = rows;
    });
  }, { immediate: true });
  const providers = computed(() => profiles.value?.length ? [...all.value, ...profiles.value] : all.value);
  const selectableProviders = computed(() => selectableChatProviders(providers.value, origin.value));
  const loading = computed(() => origin.value === undefined || profiles.value === null);
  const autoStartProvider = (preferred: string) => loading.value ? undefined : selectableProviders.value.find((provider) => provider.id === preferred && provider.found === true);
  return { providers, selectableProviders, loading, autoStartProvider };
}

export const claudeProfileGatewayPath = (id: string) => invoke<string>('claude_profile_gateway_path', { id });

export const claudeProfileLoginCommand = (id: string) => invoke<string>('claude_profile_login_command', { id });

export type AcpProviderDraft = { id: string; name: string; command: string; args: string[] };

const providers = shallowRef<readonly Provider[]>([]);
let loading: Promise<void> | null = null;

export function reloadProviders(): Promise<void> {
  if (!hasBackend) return Promise.resolve();
  loading = Promise.all([
    invoke<Provider[]>('providers_read'),
    isDesktop ? invoke<Provider[]>('claude_profile_list').catch(() => []) : Promise.resolve([]),
    isDesktop ? invoke<Provider[]>('codex_profile_list').catch(() => []) : Promise.resolve([]),
    isDesktop ? invoke<Provider[]>('cli_profile_list').catch(() => []) : Promise.resolve([]),
  ]).then(([rows, claudeProfiles, codexProfiles, cliProfiles]) => {
      providers.value = [...rows.filter((row) => !isNamedProfile(row.id)), ...claudeProfiles, ...codexProfiles, ...cliProfiles];
    })
    .catch(() => {
      providers.value = [];
    });
  return loading;
}

export function useProviders(): ShallowRef<readonly Provider[]> {
  if (!loading) void reloadProviders();
  return providers;
}

export async function loadedProviders(): Promise<readonly Provider[]> {
  await (loading ?? reloadProviders());
  return providers.value;
}

export async function saveAcpProvider(draft: AcpProviderDraft, createOnly: boolean): Promise<void> {
  await invoke<void>('providers_save_acp', { ...draft, createOnly });
  await reloadProviders();
}

export async function removeAcpProvider(id: string): Promise<void> {
  await invoke<void>('providers_remove_acp', { id });
  await reloadProviders();
}

export function readAcpAgentLog(agent: string): Promise<string> {
  return invoke<string>('acp_agent_log', { agent });
}

const LEGACY_CHAT_KINDS: ReadonlySet<string> = new Set(['cursor', 'opencode']);

export const isLegacyChatKind = (kind: string): boolean => LEGACY_CHAT_KINDS.has(kind);
