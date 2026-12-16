import { shallowRef, watch, type Ref, type ShallowRef } from 'vue';
import { hasBackend, invoke, isDesktop } from '../../bridge';

export type Provider = { id: string; name: string; acp: boolean; enabled: boolean; command: string | null; program: string | null; args: string[] | null; built_in: boolean; on_by_default: boolean; found: boolean | null; git_hosts?: string[] };

export const isClaudeProfile = (id: string) => /^claude-profile-[0-9a-hjkmnp-tv-z]{26}$/.test(id);

const OFFERED_AGENT_IDS: ReadonlySet<string> = new Set(['claude', 'codex', 'grok', 'antigravity']);

export function isOfferedProvider(provider: Provider): boolean {
  return isClaudeProfile(provider.id) || OFFERED_AGENT_IDS.has(provider.id) || (provider.acp && !provider.built_in);
}

type ClaudeProfileStatus = { signed_in: boolean; gateway: boolean; gateway_configured: boolean; email: string | null };
const claudeStatuses = shallowRef<ReadonlyMap<string, ClaudeProfileStatus>>(new Map());
export const getClaudeProfileStatus = (id: string) => claudeStatuses.value.get(id);

export async function refreshClaudeProfile(id: string): Promise<void> {
  const result = await invoke<ClaudeProfileStatus>('claude_profile_status', { id });
  claudeStatuses.value = new Map(claudeStatuses.value).set(id, result);
}

export async function saveClaudeProfile(id: string | null, name: string, gitHosts: string[]): Promise<string> {
  const saved = await invoke<string>('claude_profile_save', { id, name, gitHosts });
  await reloadProviders();
  return saved;
}

export function useClaudeProjectOrigin(path: Readonly<Ref<string | null>>) {
  const host = shallowRef<string | null>(null);
  watch(path, (repo, _, onCleanup) => {
    host.value = null;
    if (!isDesktop || !repo) return;
    let active = true;
    onCleanup(() => { active = false; });
    void invoke<string | null>('claude_profile_git_origin', { repo }).then((result) => {
      if (active) host.value = result;
    }).catch(() => undefined);
  }, { immediate: true });
  return host;
}

export const profileMatchesOrigin = (profile: Provider, host: string | null) =>
  !profile.git_hosts?.length || (host !== null && profile.git_hosts.includes(host));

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
  ]).then(([rows, profiles]) => {
      providers.value = [...rows.filter((row) => !isClaudeProfile(row.id)), ...profiles];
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

export async function saveAcpProvider(draft: AcpProviderDraft): Promise<void> {
  await invoke<void>('providers_save_acp', { ...draft });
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
